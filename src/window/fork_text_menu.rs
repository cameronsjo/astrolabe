//! FORK(text-menu): the right-click menu over text you can read but not edit. By the
//! time it opens, the text view has selected the word pressed
//! (`gpui_base::context_press`), and a Chat message or a mod's pane has said what it
//! adds. Text boxes open theirs in `fork::text_menu`.

use std::{cell::Cell, rc::Rc};

use gpui_base::{TextSelection, context_press::{PressedLink, TextPress}};

use super::*;
use crate::fork::text_menu::{self, Entry, Item, Offer, offered};

/// The host a web link goes to, or `None` for anything a person couldn't check by it:
/// another scheme, a sign-in part (`https://bank.com@evil.com`), a blank, a host that
/// isn't plain ASCII, or an address macOS and a browser read differently: a backslash, or
/// a port that isn't a number (`defaults/mods/browser-links/rules.js` refuses the same).
fn web_host(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    let authority = rest.split(['/', '?', '#']).next()?;
    let (host, port) = match authority.rfind(':') {
        Some(at) if !authority.ends_with(']') => (&authority[..at], &authority[at + 1..]),
        _ => (authority, ""),
    };
    let six = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'));
    let plain = match six {
        Some(six) => six.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.')),
        None => host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')),
    };
    let clear = !host.is_empty() && plain && port.chars().all(|c| c.is_ascii_digit());
    (web && clear && !url.contains(|c: char| c == '\\' || c.is_whitespace() || c.is_control())).then_some(host)
}

/// The most of a host the menu shows; a longer one keeps its end, which says whose it is.
const HOST_SHOWN: usize = 26;

fn shown_host(host: &str) -> String {
    match host.len().checked_sub(HOST_SHOWN) {
        Some(cut) if cut > 0 => format!("…{}", &host[cut..]),
        _ => host.to_owned(),
    }
}

fn copy_text(text: String, cx: &mut App) {
    if !text.is_empty() {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

thread_local! {
    /// The mod copy under the right press being dispatched.
    static PRESSED: Cell<Option<u64>> = const { Cell::new(None) };
}

/// How long a pane has to open a menu of its own before the pane's menu comes: a mod's own
/// arrives as a command, just after the press.
const OWN_MENU: std::time::Duration = std::time::Duration::from_millis(30);

/// Drawn behind a mod's own root, wherever that is (a pane, a float, an overlay): notes
/// a right press inside it. Listeners run in paint order here, so the copy drawn on
/// top is the one that stays noted. Going back up, this one is the last to hear the press:
/// one that nothing in the pane took is on its empty space.
pub(super) fn note_press(copy: u64) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            let seen = bounds.intersect(&window.content_mask().bounds);
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                if phase.capture() && ev.button == MouseButton::Right && seen.contains(&ev.position) {
                    PRESSED.set(Some(copy));
                    // Forgotten after the menu, which this press queues later than this.
                    window.defer(cx, |window, cx| window.defer(cx, |_, _| PRESSED.set(None)));
                } else if phase.bubble() && ev.button == MouseButton::Right && PRESSED.get() == Some(copy) && hitbox.is_hovered(window)
                    && let Some(this) = window.root::<AppWindow>().flatten()
                {
                    this.update(cx, |this, cx| this.fork_empty_press(copy, ev.position, window, cx));
                }
            });
        },
    )
    .absolute()
    .size_full()
}

impl AppWindow {
    /// What a press on a terminal tells its menu. `text`: it was on the terminal itself, not on its row.
    /// `mouse`: the program in it takes the mouse, so sending it right-clicks would do something.
    pub(super) fn fork_terminal_target(&self, slot: &str, terminal: &str, cx: &App) -> Value {
        let mouse = self.terms.get(slot).is_some_and(|term| term.view.read(cx).takes_mouse(Modifiers::default()));
        json!({ "pane": slot.trim_end_matches(SWAP), "terminal": terminal, "text": true, "mouse": mouse })
    }

    /// The pane's own menu (Split, Zoom, Close), unless the press opens another one. A mod whose empty
    /// space has a use for the right button says `"pane_menu": false` in its `mod.json`.
    fn fork_empty_press(&mut self, copy: u64, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pane, copy)) = self.copies.iter().find(|(_, held)| held.id == copy) else { return };
        if self.model.tab_of(pane).is_none() {
            return;
        }
        let own = self.view_mod(&copy.inst.name).and_then(|found| serde_json::from_str::<Value>(&std::fs::read_to_string(found.dir.join("mod.json")).ok()?).ok());
        if own.is_some_and(|manifest| manifest["pane_menu"] == false) {
            return;
        }
        let pane = pane.clone();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(OWN_MENU).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let here = window.window_handle().window_id();
                let another = text_menu::open_in(here) || crate::fork::astrolabe_modal::open_in(here) || this.overlays.iter().any(|o| matches!(o.kind, OverlayKind::Popup | OverlayKind::Dialog));
                if !another && this.model.tab_of(&pane).is_some() {
                    this.open_menu("pane", json!({ "pane": pane }), Some(at), window, cx);
                }
            });
        })
        .detach();
    }

    fn fork_text_menu(&self, press: TextPress, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Entry> {
        let find = self.find_item(PRESSED.get());
        let mut offers = text_menu::take_offers();
        offers.extend(self.pane_offers());
        let mut entries = Vec::new();
        if let Some(link) = press.link.clone() {
            entries.extend(self.link_entries(link, at, cx));
            entries.push(Entry::Line);
        }
        let words = press.kept.then(|| TextSelection::selected_text(window, cx).trim().to_owned()).filter(|w| !w.is_empty());
        let label = if offers.is_empty() { "Copy" } else { "Copy selection" };
        entries.push(
            Item::new(label, |window, cx| copy_text(TextSelection::selected_text(window, cx).trim().to_owned(), cx))
                .keys("cmd-c", "ctrl-c")
                .enabled(!press.kept || words.is_some())
                .into(),
        );
        // Asked now for whole selections; a word just selected has no range until it is drawn.
        if if press.kept { press.markdown(window, cx).is_some() } else { press.is_markdown(cx) } {
            let press = press.clone();
            entries.push(
                Item::new("Copy as markdown", move |window, cx| {
                    let text = press.markdown(window, cx).unwrap_or_else(|| TextSelection::selected_text(window, cx));
                    copy_text(text.trim().to_owned(), cx);
                })
                .into(),
            );
        }
        entries.extend(offered(offers, words));
        entries.push(Entry::Line);
        entries.extend(find.map(Entry::from));
        entries.push(Item::new("Select all", move |window, cx| press.select_all(window, cx)).keys("cmd-a", "ctrl-a").into());
        entries
    }

    /// The view a copy, paste, select all or search is for: of the terminal named, else the
    /// focused one, or none. One named that has no view here is an error, never the focused one, so
    /// a paste can't land in another agent.
    ///
    /// A terminal can be on screen twice (a peek over its own pane), so its menu's command goes
    /// to the view that was pressed, which also gets the keyboard, as a click on it does.
    pub(super) fn fork_terminal_for(&mut self, name: &str, args: &Value, person: bool, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<Entity<TerminalView>>, String> {
        let address = match args.get("terminal") {
            None | Some(Value::Null) => return Ok(self.focused_terminal(window, cx).map(|t| t.view.clone())),
            Some(Value::String(address)) => address,
            Some(_) => return Err(format!("{name} terminal must be a terminal address")),
        };
        let pressed = person.then(|| self.fork.pressed_terminal.take()).flatten().and_then(|slot| {
            let term = self.terms.get(&slot).filter(|t| t.address == *address && t.view.read(cx).on_screen_this_frame())?;
            Some((term.view.clone(), term.focus.clone(), slot))
        });
        let Some((view, focus, slot)) = pressed else {
            return self.shown_terminal_view(address, window, cx).map(Some);
        };
        if name != "terminal.copy" {
            self.focused_block = None;
            focus.focus(window, cx);
            // Its pane too: drawing does that for a pane's own terminal, not for a swapped-in one
            // or one whose Find has the keyboard, and Close would then close another pane.
            self.fork_to_pane(slot.strip_suffix(super::SWAP).unwrap_or(&slot), cx);
        }
        Ok(Some(view))
    }

    /// Makes a pane on screen the focused one.
    pub(super) fn fork_to_pane(&mut self, pane: &str, cx: &mut Context<Self>) {
        if self.focused_pane.as_deref() != Some(pane) && (self.model.tab_of(pane).is_some() || super::terminal_block(self.shown_chrome(), Some(pane)).is_some()) {
            self.model.focus_pane(pane);
            self.focused_pane = Some(pane.to_owned());
            self.synced_model_pane = self.model.focused_pane();
            self.publish(cx);
            self.save();
            cx.notify();
        }
    }

    /// A link's own items: a web page opens beside or in the person's browser, under the
    /// host it goes to, since the link's words are the writer's. Anything else (another
    /// doc, a heading, an address that hides its host) opens as a click on it does.
    fn link_entries(&self, link: PressedLink, at: Point<Pixels>, cx: &mut Context<Self>) -> Vec<Entry> {
        let url = link.url.clone();
        let mut out: Vec<Entry> = Vec::new();
        if let Some(host) = web_host(&url) {
            out.push(Entry::Note(shown_host(host).into()));
            if crate::browser::AVAILABLE {
                let (this, url) = (cx.weak_entity(), url.clone());
                out.push(
                    Item::new("Open beside", move |window, cx| {
                        let _ = this.update(cx, |this, cx| this.run("browser.open", json!({ "url": url, "place": "right" }), window, cx));
                    })
                    .into(),
                );
            }
            let url = url.clone();
            out.push(Item::new("Open in your browser", move |_, cx| cx.open_url(&url)).into());
        } else {
            out.push(Item::new("Open", move |window, cx| link.follow(at, window, cx)).into());
        }
        out.push(Item::new("Copy link", move |_, cx| copy_text(url.replace(char::is_control, ""), cx)).into());
        out
    }

    /// What the mod pressed ([`note_press`]) adds, from its `mod.json`:
    /// `"text_menu": [{ "label": "Add a comment", "command": "comment" }]`. The
    /// command goes to that one pane, as `nextCommand()`.
    fn pane_offers(&self) -> Vec<Offer> {
        let Some(copy) = PRESSED.take().and_then(|id| self.copies.values().find(|copy| copy.id == id)) else { return Vec::new() };
        let Some(found) = self.view_mod(&copy.inst.name) else { return Vec::new() };
        let id = copy.id;
        text_items(&std::fs::read_to_string(found.dir.join("mod.json")).unwrap_or_default())
            .into_iter()
            .map(|(label, command)| Offer { label: label.into(), run: Rc::new(move |_, _, _| { mods::send_command_to(id, &command); }) })
            .collect()
    }
}

/// Opens the menu for a press on text, in whichever of the app's windows it was.
pub(crate) fn text_pressed(press: TextPress, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let Some(this) = window.root::<AppWindow>().flatten() else { return };
    let entries = this.update(cx, |this, cx| this.fork_text_menu(press, at, window, cx));
    text_menu::open(entries, at, window, cx);
}

/// FORK(find): "Find…" for a press in a box that can't be typed in, as an open code file is.
pub(crate) fn pressed_find(window: &Window, cx: &App) -> Option<Entry> {
    let this = window.root::<AppWindow>().flatten()?;
    this.read(cx).find_item(PRESSED.get()).map(Entry::from)
}

/// The `(label, command)` pairs of a manifest's `text_menu`; anything else in it is skipped.
fn text_items(manifest: &str) -> Vec<(String, String)> {
    let manifest: Value = serde_json::from_str(manifest).unwrap_or_default();
    let text = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    manifest
        .get("text_menu")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| Some((text(item, "label")?, text(item, "command")?)))
        .take(4)
        .collect()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's `test` attribute would replace the standard one.
    use super::{shown_host, text_items, web_host};

    #[test]
    fn a_manifest_names_its_text_items() {
        let two = r#"{"text_menu":[{"label":"Add a comment","command":"comment"},{"label":""},7]}"#;
        assert_eq!(text_items(two), [("Add a comment".to_owned(), "comment".to_owned())]);
        assert!(text_items("not json").is_empty());
    }

    #[test]
    fn a_web_link_shows_the_host_it_goes_to() {
        assert_eq!(web_host("HTTPS://example.org:8080/a?b"), Some("example.org"));
        assert_eq!(web_host("http://[::1]:80/"), Some("[::1]"));
        for no in ["https://bank.com\\@evil.com/", "https://evil.test:x.bank.com/", "notes/plan.md", "javascript:alert(1)", "file:///etc/passwd", "https://", "https://bank.com@evil.com/", "https://a.com/x y", "https://\u{430}pple.com"] {
            assert_eq!(web_host(no), None, "{no}");
        }
        assert_eq!(shown_host("example.org"), "example.org");
        assert_eq!(shown_host("www.a-bank-you-trust.com.evil.example"), format!("…{}", &"www.a-bank-you-trust.com.evil.example"[11..]));
    }

    #[test]
    fn a_named_terminal_never_becomes_the_focused_one() {
        crate::window::fork_mods::tests::in_own_process("window::fork_text_menu::tests", "named_terminal");
    }

    #[gpui::test]
    fn named_terminal(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("named_terminal") {
            return;
        }
        let layout = serde_json::json!({ "id": "root", "type": "row", "children": [] });
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "export default () => null;", layout);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let mut ask = |args: serde_json::Value| this.fork_terminal_for("terminal.paste", &args, true, window, cx).map(|view| view.is_some());
                assert_eq!(ask(serde_json::json!({})), Ok(false));
                assert_eq!(ask(serde_json::json!({ "terminal": null })), Ok(false), "null is the same as leaving it out");
                assert!(ask(serde_json::json!({ "terminal": "gone" })).is_err());
                assert!(ask(serde_json::json!({ "terminal": 7 })).is_err());
            })
        });
    }

    #[test]
    fn a_terminals_menu_knows_whether_its_program_takes_the_mouse() {
        crate::window::fork_mods::tests::in_own_process("window::fork_text_menu::tests", "program_mouse");
    }

    #[gpui::test]
    fn program_mouse(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("program_mouse") {
            return;
        }
        let layout = serde_json::json!({ "id": "context", "type": "block", "content": { "tab": "active" } });
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "export default () => null;", layout);
        let term = view.update_in(cx, |this, window, cx| {
            this.model = crate::model::Model::default();
            this.model.add_space("space", "test", "/", crate::window::Tab::new("tab", "", "a", "probe-a"));
            this.model.focus_pane("a");
            this.live.insert("probe-a".into(), serde_json::json!({ "address": "probe-a" }));
            this.sync(window, cx);
            this.terms["a"].view.clone()
        });
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..3 {
                cx.executor().advance_clock(std::time::Duration::from_millis(100));
                cx.run_until_parked();
                cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                });
            }
        };
        settle(cx);
        // Right-clicks the terminal: what its menu was told, or `None` when no menu opened.
        let press = |modifiers: gpui::Modifiers, cx: &mut gpui::VisualTestContext| {
            let at = view.read_with(cx, |this, _| this.bounds.borrow()["a"].center());
            cx.simulate_mouse_move(at, None, modifiers);
            cx.simulate_mouse_down(at, gpui::MouseButton::Right, modifiers);
            cx.simulate_mouse_up(at, gpui::MouseButton::Right, modifiers);
            settle(cx);
            let told = view.update_in(cx, |this, window, cx| {
                let popup = this.overlays.iter().find(|o| matches!(o.kind, crate::window::OverlayKind::Popup))?;
                let (id, slot) = (popup.id.clone(), popup.slot.clone());
                let target = this.copies[&slot].inst.props["target"].clone();
                this.close_overlay(&id, window, cx);
                Some(target)
            });
            settle(cx);
            told
        };
        let output = |bytes: &[u8], cx: &mut gpui::VisualTestContext| {
            term.update(cx, |term, cx| term.ingest_test_output(bytes, cx));
            settle(cx);
        };
        let target = |mouse: bool| Some(serde_json::json!({ "pane": "a", "terminal": "probe-a", "text": true, "mouse": mouse }));
        let shift = gpui::Modifiers::shift();
        assert_eq!(press(Default::default(), cx), target(false), "a shell's prompt");
        output(b"\x1b[?1000h\x1b[?1006h", cx);
        assert_eq!(press(Default::default(), cx), target(true), "a program that takes the mouse");
        // Sent to the program: a plain press is its own, and Shift still opens the menu.
        view.update(cx, |this, cx| {
            this.live.insert("probe-a".into(), serde_json::json!({ "address": "probe-a", "labels": { "herdr.right-click": "program" } }));
            this.tell_term(&term, "probe-a", cx);
        });
        assert_eq!(press(Default::default(), cx), None, "the program's own right-click");
        assert_eq!(press(shift, cx), target(true), "Shift+right-click is always the menu");
        // The program quit with the setting on: a plain press opens the menu again.
        output(b"\x1b[?1006l\x1b[?1000l", cx);
        assert_eq!(press(Default::default(), cx), target(false));
    }

    #[test]
    fn a_swapped_in_terminals_menu_focuses_its_pane_and_keeps_the_swap() {
        crate::window::fork_mods::tests::in_own_process("window::fork_text_menu::tests", "pressed_swap");
    }

    #[gpui::test]
    fn pressed_swap(cx: &mut gpui::TestAppContext) {
        use crate::window::{Axis, Tab};
        if !crate::window::fork_mods::tests::running_alone("pressed_swap") {
            return;
        }
        let layout = serde_json::json!({ "id": "context", "type": "block", "content": { "tab": "active" } });
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "export default () => null;", layout);
        view.update_in(cx, |this, window, cx| {
            this.model = crate::model::Model::default();
            let mut tab = Tab::new("tab", "", "a", "probe-a");
            tab.root.split("a", Axis::Row, crate::model::pane("b", "probe-b"), "split".into());
            this.model.add_space("space", "test", "/", tab);
            this.model.focus_pane("a");
            this.live.insert("probe-c".into(), serde_json::json!({ "state": "live" }));
            this.swapped.insert("b".into(), "probe-c".into());
            this.sync(window, cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.update_in(cx, |this, window, cx| {
            this.focused_pane = Some("a".into());
            let named = serde_json::json!({ "terminal": "probe-c" });
            this.fork.pressed_terminal = Some("b#swap".into());
            this.fork_terminal_for("terminal.copy", &named, true, window, cx).unwrap().unwrap();
            assert_eq!(this.focused_pane.as_deref(), Some("a"), "Copy leaves the keyboard where it was");
            this.fork.pressed_terminal = Some("b#swap".into());
            let found = this.fork_terminal_for("terminal.paste", &named, true, window, cx).unwrap().unwrap();
            assert_eq!(found, this.terms["b#swap"].view);
            assert!(this.terms["b#swap"].focus.is_focused(window));
            assert_eq!(this.focused_pane.as_deref(), Some("b"));
            assert_eq!(this.model.focused_pane().as_deref(), Some("b"));
            assert!(this.swapped.contains_key("b"));
            // A path goes to what the pane shows, never to the terminal under it, nor to another machine's.
            this.model.focus_pane("a");
            this.focused_pane = Some("a".into());
            let far = this.run_as("terminal.put_path", serde_json::json!({ "path": "/x", "pane": "b", "on": "box" }), true, window, cx);
            assert!(far["error"].is_string());
            assert_eq!(this.focused_pane.as_deref(), Some("a"));
            let here = this.run_as("terminal.put_path", serde_json::json!({ "path": "/x", "pane": "b" }), true, window, cx);
            assert!(here["error"].is_null(), "{here}");
            assert!(this.terms["b#swap"].focus.is_focused(window));
            assert!(this.swapped.contains_key("b"));
        });
    }

    #[test]
    fn a_panes_text_opens_the_menu_with_what_its_mod_adds() {
        crate::window::fork_mods::tests::in_own_process("window::fork_text_menu::tests", "pane_menu");
    }

    #[gpui::test]
    fn pane_menu(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("pane_menu") {
            return;
        }
        let probe = r#"import { View, div } from "gpui-kit";
import { TextView } from "gpui-base";
import { nextCommand, props, setShared } from "herdr";
export default class Probe extends View {
  init(_, cx) { const at = props()?.at ?? "pane"; cx.spawn(async () => { for (;;) setShared("probe.heard", `${at}: ${await nextCommand()}`); }); }
  render() { return div().w(320).h(100).occlude().p(20).child(TextView.markdown("t", "[linked](https://example.org/a) words").selectable(true)); }
}
"#;
        // `occlude`: an overlay hides presses from the window's root, and its text has a menu all the same.
        let layout = serde_json::json!({ "id": "work", "type": "block", "content": { "mod": "probe" },
            "floating": [{ "id": "over", "edge": "bottom", "align": "center", "content": { "mod": "probe", "props": { "at": "float" } } }] });
        let (view, cx) = crate::window::tests::open_window(cx, "probe", probe, layout);
        std::fs::write(crate::mods::app_dir().join("mods/probe/mod.json"), r#"{"text_menu":[{"label":"Add a comment","command":"comment"}]}"#).unwrap();
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..3 {
                cx.executor().advance_clock(std::time::Duration::from_millis(100));
                cx.run_until_parked();
                cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                });
            }
        };
        let right_click_in = |slot: &str, cx: &mut gpui::VisualTestContext| {
            // From the pane's own corner: Windows draws a title row above it.
            let pane = view.read_with(cx, |this, _| this.bounds.borrow()[slot].origin);
            let at = pane + gpui::point(gpui::px(30.), gpui::px(28.));
            cx.simulate_mouse_move(at, None, Default::default());
            cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
            cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
            settle(cx);
        };
        let right_click = |cx: &mut gpui::VisualTestContext| right_click_in("work", cx);
        let pick = |cx: &mut gpui::VisualTestContext, item: &'static str| {
            let at = cx.debug_bounds(item).unwrap_or_else(|| panic!("no {item}")).center();
            cx.simulate_mouse_move(at, None, Default::default());
            cx.simulate_click(at, Default::default());
            settle(cx);
        };
        let copied = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default());
        settle(cx);
        right_click(cx);
        pick(cx, "text-menu-Copy link");
        assert_eq!(copied(cx), "https://example.org/a");
        right_click(cx);
        pick(cx, "text-menu-Copy selection");
        assert_eq!(copied(cx), "linked");
        right_click(cx);
        pick(cx, "text-menu-Add a comment");
        assert_eq!(crate::mods::shared("probe.heard"), Some(serde_json::json!("pane: comment")));
        // A float over that pane: its own copy gets the command, not the covered one.
        right_click_in("float:over", cx);
        pick(cx, "text-menu-Add a comment");
        assert_eq!(crate::mods::shared("probe.heard"), Some(serde_json::json!("float: comment")));
        // The keyboard stays with the open menu when the window hands it back.
        right_click(cx);
        cx.simulate_keystrokes("down enter");
        settle(cx);
        cx.update(|window, _| assert!(!crate::fork::text_menu::open_in(window.window_handle().window_id())));
    }

    #[test]
    fn a_press_on_a_panes_empty_space_opens_the_panes_menu() {
        crate::window::fork_mods::tests::in_own_process("window::fork_text_menu::tests", "empty_space");
    }

    #[gpui::test]
    fn empty_space(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("empty_space") {
            return;
        }
        // Its top 40 px have a menu of their own; the rest is empty.
        let probe = r#"import { View, div } from "gpui-kit";
import { copyId, run } from "herdr";
export default class Probe extends View {
  render() { return div().size_full().child(div().id("row").w_full().h(40).on_mouse_down("right", () => run("pane.menu", { copy: copyId(), items: [{ label: "Open" }] }))); }
}
"#;
        let layout = serde_json::json!({ "id": "context", "type": "block", "content": { "tab": "active" } });
        let (view, cx) = crate::window::tests::open_window(cx, "probe", probe, layout);
        view.update_in(cx, |this, window, cx| {
            this.model = crate::model::Model::default();
            let mut tab = crate::window::Tab::new("tab", "", "a", "unused");
            tab.root = serde_json::from_value(serde_json::json!({ "id": "a", "type": "block", "content": { "mod": "probe" } })).unwrap();
            this.model.add_space("space", "test", "/", tab);
            this.model.focus_pane("a");
            this.sync(window, cx);
        });
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..3 {
                cx.executor().advance_clock(std::time::Duration::from_millis(100));
                cx.run_until_parked();
                cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                });
            }
        };
        settle(cx);
        let press = |down: f32, cx: &mut gpui::VisualTestContext| {
            let at = view.read_with(cx, |this, _| this.bounds.borrow()["a"].origin) + gpui::point(gpui::px(40.), gpui::px(down));
            cx.simulate_mouse_move(at, None, Default::default());
            cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
            cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
            settle(cx);
        };
        let popups = |cx: &mut gpui::VisualTestContext| view.read_with(cx, |this, _| this.overlays.iter().filter(|o| matches!(o.kind, crate::window::OverlayKind::Popup)).count());
        press(20., cx);
        cx.update(|window, _| assert!(crate::fork::text_menu::open_in(window.window_handle().window_id()), "the row's own menu"));
        assert_eq!(popups(cx), 0, "and no second one");
        cx.simulate_keystrokes("escape");
        settle(cx);
        press(90., cx);
        assert_eq!(popups(cx), 1, "the pane's menu");
        std::fs::write(crate::mods::app_dir().join("mods/probe/mod.json"), r#"{"pane_menu":false}"#).unwrap();
        view.update_in(cx, |this, window, cx| {
            let id = this.overlays[0].id.clone();
            this.close_overlay(&id, window, cx);
        });
        settle(cx);
        press(90., cx);
        assert_eq!(popups(cx), 0, "a mod that uses the right button itself");
    }
}
