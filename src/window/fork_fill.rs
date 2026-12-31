//! FORK(fill-tab): the button at the right end of a pane's top row that makes the pane fill its
//! tab, and shows every pane again (`pane.zoom`). The window draws it over the pane's header, as
//! it does the grip, so every kind of pane has the same one in the same corner. On the astrolabe
//! layout only: the others have their own zoom button under the pointer. Each header keeps room
//! for it: `endRoom` in `sheet-pane/fork.js`, `headRow` in `toolbar.js`.

use super::*;

/// The button's height, its width beside other panes, and its distance from the pane's edge.
const TALL: f32 = 22.;
const WIDE: f32 = 24.;
const EDGE: f32 = 10.;

/// How far a grip at the end of the row moves in for the button.
pub(super) const GRIP_SHIFT: f32 = WIDE + 4.;

/// What the button of `pane` says: None without one (the tab has no other pane), else how
/// many panes the tab has while this one fills it.
fn fills(tab: &Tab, pane: &str) -> Option<Option<usize>> {
    let count = crate::fork::scenes::on_screen(&tab.root).len(); // FORK(scenes): not the ones off screen
    if count < 2 || !tab.root.find(pane).is_some_and(Node::is_pane) {
        return None;
    }
    Some((tab.zoomed.as_deref() == Some(pane)).then_some(count))
}

/// Text on a header in a program's own color, black or white, as `programInk` in `sheet-pane` picks it.
fn ink(bg: crate::vt::Rgb) -> Hsla {
    let linear = |v: u8| {
        let v = f32::from(v) / 255.;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let light = 0.2126 * linear(bg.0) + 0.7152 * linear(bg.1) + 0.0722 * linear(bg.2);
    if (light + 0.05) / 0.05 >= 1.05 / (light + 0.05) { gpui::black() } else { gpui::white() }
}

struct Tip(String);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().m(settings::z(4.)).px(settings::z(8.)).py(settings::z(3.)).rounded(settings::z(6.))
            .bg(c("popover")).border_1().border_color(c("border")).text_color(c("foreground")).text_size(settings::z(12.))
            .child(self.0.clone())
    }
}

/// `says`, with the key that does the same when one is set.
fn tip(says: &str) -> String {
    match crate::keys::listing().into_iter().find(|(section, _, action)| section == "global" && action == "pane.zoom") {
        Some((_, key, _)) => format!("{says} ({})", crate::keys::shortcut_label(&key)),
        None => says.to_owned(),
    }
}

impl AppWindow {
    /// The room at the end of the slim header the window draws itself: `endRoom` for one row.
    pub(super) fn fork_fill_room(&self, pane: &str, bare: f32) -> f32 {
        if self.chrome.terminal_menu.as_deref() != Some("astrolabe-menu") { return bare; }
        self.model.active_tab().and_then(|t| fills(t, pane)).map_or(bare, |filling| if filling.is_some() { 92. } else { 42. })
    }

    /// `row`: the height of the pane's top row, None for a pane with none.
    pub(super) fn fork_fill_button(&self, pane: &str, row: Option<f32>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = row.filter(|_| self.chrome.terminal_menu.as_deref() == Some("astrolabe-menu"))?;
        let filling = fills(self.model.active_tab()?, pane)?;
        // A header in the program's color, faded with its pane as `render_node` fades it.
        let veil = self.veil(self.pane_frame().and_then(|f| f.style.veil), pane);
        let own = self.pane_term(pane).and_then(|t| t.view.read(cx).program_background()).map(|color| ink(Self::veiled_program_background(color, veil)));
        let (quiet, strong) = (own.unwrap_or_else(|| c("muted")), own.unwrap_or_else(|| c("foreground")));
        let lift = own.map_or_else(|| c("hover"), |ink| ink.opacity(0.12));
        let id = SharedString::from(format!("fill-{pane}"));
        let icon: &'static [u8] = if filling.is_some() { include_bytes!("../../defaults/mods/pane/unzoom.svg") } else { include_bytes!("../../defaults/mods/pane/zoom.svg") };
        let says = if filling.is_some() { "Show all panes" } else { "Fill the tab" };
        let pane = pane.to_owned();
        Some(div().id(id.clone()).debug_selector({ let id = id.clone(); move || id.to_string() }).group(id.clone())
            .role(gpui::Role::Button).aria_label(says)
            .absolute().top(settings::z((row - TALL) / 2.)).right(settings::z(EDGE))
            .h(settings::z(TALL)).min_w(settings::z(WIDE)).px(settings::z(5.)).rounded(settings::z(6.))
            .flex().items_center().justify_center().gap(settings::z(5.))
            .text_size(settings::z(12.)).font_weight(gpui::FontWeight::MEDIUM).text_color(strong)
            .when(filling.is_some(), |el| el.bg(own.map_or_else(|| c("selected"), |ink| ink.opacity(0.16))))
            .hover(move |s| s.bg(lift))
            .cursor(CursorStyle::PointingHand)
            .tooltip(move |_, cx| cx.new(|_| Tip(tip(says))).into())
            // Not a press on the header under it. A right-click still opens that one's menu.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.run_as("pane.zoom", json!({ "pane": pane }), true, window, cx);
            }))
            .child(svg().data(icon).size(settings::z(14.)).flex_none().text_color(if filling.is_some() { strong } else { quiet })
                .group_hover(id, move |s| s.text_color(strong)))
            .children(filling.map(|n| format!("{n} panes")))
            .into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Content, EDGE, Node, Tab, ink, settings};
    use serde_json::json;
    use crate::window::fork_mods::tests::{in_own_process, running_alone};

    #[test]
    fn ink_is_what_reads_on_the_color() {
        assert_eq!(ink(crate::vt::Rgb(255, 255, 255)), gpui::black());
        assert_eq!(ink(crate::vt::Rgb(0x18, 0x57, 0x95)), gpui::white());
        assert_eq!(ink(crate::vt::Rgb(0, 0, 0)), gpui::white());
    }

    #[test]
    fn the_button_fills_the_tab_and_shows_every_pane_again() {
        in_own_process("window::fork_fill::tests", "fill_button");
    }

    #[gpui::test]
    fn fill_button(cx: &mut gpui::TestAppContext) {
        if !running_alone("fill_button") {
            return;
        }
        let pane = |id: &str| json!({ "id": id, "type": "block", "content": { "mod": "unused" } });
        let tree = |children: serde_json::Value| serde_json::from_value::<Node>(json!({ "id": "a", "type": "row", "children": children })).unwrap();
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", json!({
            "id": "main", "type": "block", "terminal_menu": "astrolabe-menu",
            "content": { "tab": "active", "pane": { "header": { "content": { "mod": "unused" }, "height": 32 } } }
        }));
        view.update_in(cx, |this, window, cx| {
            let mut tab = Tab::new("a", "a", "pa", "t1");
            tab.root = tree(json!([pane("pa")])); // mod panes: a terminal needs its library
            tab.focused = Some("pa".into());
            this.model.add_space("s1", "one", "", tab);
            this.model.select_tab("a");
            this.sync(window, cx);
        });
        let places = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            [cx.debug_bounds("fill-pa"), cx.debug_bounds("fill-pb")]
        };
        let zoomed = |cx: &mut gpui::VisualTestContext| view.read_with(cx, |this, _| this.model.active_tab().unwrap().zoomed.clone());
        assert_eq!(places(cx), [None, None], "a pane alone already fills its tab");
        view.update_in(cx, |this, window, cx| {
            this.model.tab_mut("a").unwrap().root = tree(json!([pane("pa"), pane("pb")]));
            assert!(this.model.focus_pane("pb"));
            this.sync(window, cx);
        });
        let [Some(a), Some(b)] = places(cx) else { panic!("each pane has one") };
        let edge = view.read_with(cx, |this, _| this.bounds.borrow()["pa"]).right();
        assert_eq!(f32::from(edge - a.right()), f32::from(settings::z(EDGE)));
        assert_eq!(a.top(), b.top());
        cx.simulate_click(a.center(), Default::default());
        assert_eq!(zoomed(cx).as_deref(), Some("pa"), "it fills with its own pane, not the focused one");
        let [Some(wide), None] = places(cx) else { panic!("only the pane that shows has one") };
        assert!(wide.size.width > a.size.width, "it says how many panes there are");
        view.read_with(cx, |this, _| {
            let doc = Content::Mod { name: "astrolabe-doc".into(), props: json!({}) };
            assert!(this.fork_own_head(Some(&doc)), "a Doc keeps its own two rows while it fills the tab");
            assert_eq!(this.fork_grip_row(Some(&doc), Some(32.)), Some(36.), "so the button stays level with its first row");
            assert_eq!((this.fork_fill_room("pa", 10.), this.fork_fill_room("main", 10.)), (92., 10.));
        });
        cx.simulate_click(wide.center(), Default::default());
        assert_eq!(zoomed(cx), None);
        // Other layouts have their own button under the pointer.
        view.update_in(cx, |this, _, cx| { this.chrome.terminal_menu = None; cx.notify(); });
        assert_eq!(places(cx), [None, None]);
    }
}
