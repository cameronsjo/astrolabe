//! FORK(text-menu): the right-click menu over text you can read but not edit. The
//! window's root hears a right press last, so by then the text view under it has
//! selected the word (`gpui_base::context_press`), and a Chat message or a mod's
//! pane has said what it adds. Text boxes open theirs in `fork::text_menu`.

use std::rc::Rc;

use gpui_base::{TextSelection, context_press::PressedLink};

use super::*;
use crate::fork::text_menu::{self, Entry, Item, Offer};

/// How much of a link's scheme and host decides "a web page".
fn is_web(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    url.starts_with("https://") || url.starts_with("http://")
}

fn copy_text(text: String, cx: &mut App) {
    if !text.is_empty() {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

impl AppWindow {
    pub(super) fn fork_text_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = gpui_base::context_press::take_text_press(cx);
        let mut offers = text_menu::take_offers();
        let Some(press) = press else {
            // Not on text: only a view that adds something of its own has a menu here.
            if !offers.is_empty() {
                text_menu::open(offered(offers, None), ev.position, window, cx);
            }
            return;
        };
        offers.extend(self.pane_offers(ev.position));
        let mut entries = Vec::new();
        if let Some(link) = press.link.clone() {
            entries.extend(self.link_entries(link, ev.position, cx));
            entries.push(Entry::Line);
        }
        let words = press.kept.then(|| TextSelection::selected_text(window, cx).trim().to_owned()).filter(|w| !w.is_empty());
        let label = if offers.is_empty() { "Copy" } else { "Copy selection" };
        entries.push(
            Item::new(label, |window, cx| copy_text(TextSelection::selected_text(window, cx).trim().to_owned(), cx)).keys("cmd-c", "ctrl-c").into(),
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
        entries.push(Item::new("Select all", move |window, cx| press.select_all(window, cx)).keys("cmd-a", "ctrl-a").into());
        text_menu::open(entries, ev.position, window, cx);
    }

    /// A link's own items: a web page opens beside or in the person's browser,
    /// anything else (another doc, a heading) as a click on it does.
    fn link_entries(&self, link: PressedLink, at: Point<Pixels>, cx: &mut Context<Self>) -> Vec<Entry> {
        let url = link.url.clone();
        let mut out: Vec<Entry> = Vec::new();
        if is_web(&url) {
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
        out.push(Item::new("Copy link", move |_, cx| copy_text(url.to_string(), cx)).into());
        out
    }

    /// What the mod under the pointer adds, from its `mod.json`:
    /// `"text_menu": [{ "label": "Add a comment", "command": "comment" }]`. The
    /// command goes to that one pane, as `nextCommand()`.
    fn pane_offers(&self, at: Point<Pixels>) -> Vec<Offer> {
        let bounds = self.bounds.borrow();
        if self.overlays.iter().any(|o| bounds.get(&o.slot).is_some_and(|b| b.contains(&at))) {
            return Vec::new();
        }
        let Some((slot, inst)) = self.visible().1.into_iter().find(|(slot, _)| bounds.get(slot).is_some_and(|b| b.contains(&at))) else {
            return Vec::new();
        };
        let (Some(copy), Some(found)) = (self.copies.get(&slot), self.view_mod(&inst.name)) else { return Vec::new() };
        let id = copy.id;
        text_items(&std::fs::read_to_string(found.dir.join("mod.json")).unwrap_or_default())
            .into_iter()
            .map(|(label, command)| Offer { label: label.into(), run: Rc::new(move |_, _, _| { mods::send_command_to(id, &command); }) })
            .collect()
    }
}

fn offered(offers: Vec<Offer>, words: Option<String>) -> Vec<Entry> {
    offers
        .into_iter()
        .map(|offer| {
            let words = words.clone();
            Item::new(offer.label, move |window, cx| (offer.run)(words.clone(), window, cx)).into()
        })
        .collect()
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
    use super::{is_web, text_items};

    #[test]
    fn a_manifest_names_its_text_items() {
        let two = r#"{"text_menu":[{"label":"Add a comment","command":"comment"},{"label":""},7]}"#;
        assert_eq!(text_items(two), [("Add a comment".to_owned(), "comment".to_owned())]);
        assert!(text_items("not json").is_empty());
    }

    #[test]
    fn only_a_web_address_opens_beside() {
        assert!(is_web("HTTPS://example.org"));
        assert!(!is_web("notes/plan.md") && !is_web("javascript:alert(1)") && !is_web("file:///etc/passwd"));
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
import { nextCommand, setShared } from "herdr";
export default class Probe extends View {
  init(_, cx) { cx.spawn(async () => { for (;;) setShared("probe.heard", String(await nextCommand())); }); }
  render() { return div().size_full().p(20).child(TextView.markdown("t", "[linked](https://example.org/a) words").selectable(true)); }
}
"#;
        let layout = serde_json::json!({ "id": "work", "type": "block", "content": { "mod": "probe" } });
        let (_, cx) = crate::window::tests::open_window(cx, "probe", probe, layout);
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
        let right_click = |cx: &mut gpui::VisualTestContext| {
            let at = gpui::point(gpui::px(35.), gpui::px(30.));
            cx.simulate_mouse_move(at, None, Default::default());
            cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
            cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
            settle(cx);
        };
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
        assert_eq!(crate::mods::shared("probe.heard"), Some(serde_json::json!("comment")));
        // The keyboard stays with the open menu when the window hands it back.
        right_click(cx);
        cx.simulate_keystrokes("down enter");
        settle(cx);
        cx.update(|window, _| assert!(!crate::fork::text_menu::open_in(window.window_handle().window_id())));
    }
}
