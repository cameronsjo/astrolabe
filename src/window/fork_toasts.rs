//! FORK(toasts): where the toast stack hangs. On a wide window the upstream
//! bottom-right corner is far from where people look, so the stack hangs from
//! the top of the panes, centered on the window, by default. The layout option
//! `toast_position` picks `top` (the default), `pane` (the top center of the focused pane) or
//! `corner` (upstream's place). `src/window.rs` carries one call site.
//! FORK(toast-max): the option `toast_max` caps how many show at once; the
//! "needs you" cards that made room are counted under the stack.

use super::*;

/// The option's key, and its values.
const OPTION: &str = "toast_position";
const PANE: &str = "pane";
const CORNER: &str = "corner";

/// FORK(toast-max): the layout option capping how many toasts show at once
/// (`1`, `3` or `5`; missing: no cap, as upstream).
const MAX_OPTION: &str = "toast_max";

/// Per window (by entity id): agents whose "needs you" card made room for a
/// newer one. They are still in Needs you, and the stack says how many
/// ("+2 more in Needs you"). A fork-side table, so the window struct stays upstream's.
static CROWDED: std::sync::Mutex<std::collections::BTreeMap<gpui::EntityId, std::collections::BTreeSet<String>>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

fn crowded() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<gpui::EntityId, std::collections::BTreeSet<String>>> {
    CROWDED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The cap a `toast_max` value sets: a whole number from 1, given as a number
/// or a string (choice values are strings).
pub(super) fn max_toasts(value: Option<&Value>) -> Option<usize> {
    let n = match value? {
        Value::Number(n) => n.as_u64()?,
        Value::String(s) => s.parse().ok()?,
        _ => return None,
    };
    usize::try_from(n).ok().filter(|n| *n >= 1)
}

/// The line under the stack, or none.
pub(super) fn more_line(count: usize) -> Option<String> {
    (count > 0).then(|| format!("+{count} more in Needs you"))
}

/// A strip the stack is centered in: its left edge, width and top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hang {
    pub left: Pixels,
    pub width: Pixels,
    pub top: Pixels,
}

/// A card's width before zoom: the window's toast overlay size (`src/window.rs`).
const CARD_W: f32 = 340.0;

/// Room between the strip's top and the first card.
fn drop_by() -> Pixels {
    settings::z(12.0)
}

/// Where the stack hangs, or `None` for the corner. `position` is the
/// option's value (a missing or unknown value means `top`), `focused` the
/// focused pane's bounds and `panes` every shown pane's bounds, all as last
/// painted. With no pane on screen the strip is the whole window.
///
/// `top` centers the cards on the window, not on the panes: centered on the
/// panes, the sidebar pushed them half its width right of the window's middle,
/// which read as off center. The strip stays over the panes, so a card never
/// covers the sidebar; when that strip would be narrower than one `card`
/// (under half a card of pane on the nearer side of the window's middle), the
/// cards center on the panes instead.
pub(super) fn hang(position: Option<&str>, focused: Option<Bounds<Pixels>>, panes: &[Bounds<Pixels>], viewport: Size<Pixels>, inset: Pixels, card: Pixels) -> Option<Hang> {
    let strip = |left: Pixels, right: Pixels, top: Pixels| Hang { left, width: (right - left).max(px(1.0)), top: top + drop_by() };
    let whole = strip(px(0.0), viewport.width, inset - drop_by());
    let on = |b: Bounds<Pixels>| strip(b.left(), b.right(), b.top());
    match position {
        Some(CORNER) => None,
        Some(PANE) => Some(focused.or_else(|| over(panes)).map_or(whole, on)),
        _ => Some(over(panes).map_or(whole, |b| {
            let middle = viewport.width / 2.0;
            let half = (middle - b.left()).min(b.right() - middle);
            if half * 2.0 >= card { strip(middle - half, middle + half, b.top()) } else { on(b) }
        })),
    }
}

/// The smallest box holding every pane.
fn over(panes: &[Bounds<Pixels>]) -> Option<Bounds<Pixels>> {
    let first = *panes.first()?;
    Some(panes.iter().skip(1).fold(first, |acc, b| {
        let origin = point(acc.left().min(b.left()), acc.top().min(b.top()));
        let corner = point(acc.right().max(b.right()), acc.bottom().max(b.bottom()));
        Bounds::from_corners(origin, corner)
    }))
}

impl AppWindow {
    /// A toast that waits has at least this long left once it is drawn (see [`Self::toast_waits`]).
    pub(super) fn hold_toasts(&mut self, now: Instant, viewport: Size<Pixels>) {
        let until = now + Duration::from_secs(4);
        let waiting: Vec<usize> = (0..self.overlays.len()).filter(|&i| self.toast_waits(&self.overlays[i], viewport)).collect();
        for i in waiting {
            self.overlays[i].expires = self.overlays[i].expires.map(|e| e.max(until));
        }
    }

    /// Whether a toast isn't drawn now: the command palette opens where the stack hangs, so a toast
    /// waits for it to close. In the corner nothing is in its way.
    pub(super) fn toast_waits(&self, overlay: &Overlay, viewport: Size<Pixels>) -> bool {
        overlay.kind == OverlayKind::Toast && self.overlays.iter().any(|o| o.id == "palette") && self.toast_hang(viewport, px(0.0)).is_some()
    }

    /// The toast stack, and where it goes: `(Some(stack), None)` keeps it in
    /// the corner column, `(None, Some(element))` hangs it (see [`hang`]).
    /// Nothing is read unless a toast is up; the "+N more" line shows only
    /// under cards, so it goes when the last card does.
    pub(super) fn toast_stack(&self, toasts: Vec<OverlaySlot>, viewport: Size<Pixels>, inset: Pixels, shadow: Pixels, gap: Pixels, cx: &mut Context<Self>) -> (Option<Stateful<Div>>, Option<AnyElement>) {
        if toasts.is_empty() {
            return (None, None);
        }
        let at = self.toast_hang(viewport, inset);
        let stack = div().id(TOAST_STACK_ID).p(shadow).m(-shadow)
            .min_h_0().overflow_y_scroll().track_scroll(&self.toast_scroll)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex().flex_col().map(|d| if at.is_some() { d.items_center() } else { d.items_end() }).gap(gap)
            .children(toasts.into_iter().rev())
            // FORK(toast-max): the "needs you" cards that made room for newer ones.
            .children(more_line(self.crowded_count(cx)).map(|line| {
                div().id("toast-more").occlude().flex_none().px(settings::z(8.0)).py(settings::z(2.0)).rounded_md().cursor_pointer()
                    .text_size(settings::z(12.0)).text_color(c("dim")).hover(|s| s.text_color(c("foreground")))
                    .on_click(cx.listener(|this, _, w, cx| {
                        crowded().remove(&cx.entity_id()); // seen: the list shows them all
                        this.run("astrolabe-needs-you.open", json!({}), w, cx);
                    }))
                    .child(line)
            }));
        match at {
            None => (Some(stack), None),
            Some(at) => (None, Some(hung(stack, at, viewport, inset))),
        }
    }

    /// FORK(toast-max): after an agent's toast opens, closes the oldest
    /// toasts past the layout's `toast_max`. A "needs you" card that goes this
    /// way is counted under the stack while its agent still needs you.
    pub(super) fn cap_toasts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = self.chrome.resolve_options(self.person.layouts.get(&self.layout_name).unwrap_or(&Value::Null));
        let Some(max) = max_toasts(options.get(MAX_OPTION)) else {
            crowded().remove(&cx.entity_id());
            return;
        };
        // FORK(astrolabe-actions): one that offers Undo or Try again (a `verb`, and no agent's `kind`)
        // neither counts nor closes: its button is the only way back.
        let offers = |id: &str| self.copies.get(&format!("overlay:{id}")).is_some_and(|c| c.inst.props["verb"].is_string() && c.inst.props["kind"].is_null());
        let toasts: Vec<String> = self.overlays.iter().filter(|o| o.kind == OverlayKind::Toast && !offers(&o.id)).map(|o| o.id.clone()).collect();
        for id in toasts.iter().take(toasts.len().saturating_sub(max)) {
            let needs = self.copies.get(&format!("overlay:{id}")).is_some_and(|c| c.inst.props["kind"] == "needs");
            if let Some(home) = id.strip_prefix("agent-toast:").filter(|_| needs) {
                crowded().entry(cx.entity_id()).or_default().insert(home.to_owned());
            }
            self.close_overlay(id, window, cx);
        }
    }

    /// How many crowded-out agents still need the person and have no card up.
    /// An agent leaves the count once nothing under it needs you (its card
    /// names the top agent, the wait may be a sub-agent's), or once its own
    /// card is back up (a card that later times out on its own was seen).
    pub(super) fn crowded_count(&self, cx: &Context<Self>) -> usize {
        let mut all = crowded();
        let Some(homes) = all.get_mut(&cx.entity_id()) else { return 0 };
        homes.retain(|home| {
            let blocked = self.model.agents.iter()
                .any(|(addr, a)| matches!(a.word.as_deref(), Some("blocked" | "error")) && self.root_agent(addr) == *home);
            let shown = self.overlays.iter().any(|o| o.id.strip_prefix("agent-toast:") == Some(home.as_str()));
            blocked && !shown
        });
        homes.len()
    }

    fn toast_hang(&self, viewport: Size<Pixels>, inset: Pixels) -> Option<Hang> {
        let options = self.chrome.resolve_options(self.person.layouts.get(&self.layout_name).unwrap_or(&Value::Null));
        let position = options.get(OPTION).and_then(Value::as_str);
        let bounds = self.bounds.borrow();
        // Only panes drawn now: the bounds of a pane hidden by a zoom stay in the map.
        let shown: Vec<(String, Bounds<Pixels>)> = self.model.active_tab().into_iter()
            .flat_map(|tab| tab.shown().visible_blocks().into_iter().filter(|n| n.is_pane()).map(|n| n.id.clone()))
            .filter_map(|id| bounds.get(&id).copied().map(|b| (id, b)))
            .collect();
        let focused = self.model.focused_pane().and_then(|id| shown.iter().find(|(p, _)| *p == id).map(|(_, b)| *b));
        let panes: Vec<_> = shown.into_iter().map(|(_, b)| b).collect();
        hang(position, focused, &panes, viewport, inset, settings::z(CARD_W))
    }
}

/// The stack, centered in its strip and kept on screen. The strip has no
/// handlers, so clicks and scrolls beside the cards reach what is under it.
fn hung(stack: Stateful<Div>, at: Hang, viewport: Size<Pixels>, inset: Pixels) -> AnyElement {
    div().absolute().left(at.left).top(at.top).w(at.width)
        .max_h((viewport.height - at.top - inset).max(px(0.0)))
        .flex().flex_col().items_center()
        .child(stack.max_w(at.width)) // a narrow pane narrows the cards, never spills them
        .into_any_element()
}

/// Root `options` holding only `toast_max`, defaulting to `max`.
#[cfg(test)]
pub(super) fn max_option(max: &str) -> Value {
    json!({ (MAX_OPTION): { "kind": "choice", "label": "At most on screen", "default": max, "choices": [
        { "value": "1", "label": "1" }, { "value": "3", "label": "3" }
    ] } })
}

/// Root `options` holding only `toast_position`, defaulting to `corner`: for
/// window tests that click where upstream puts the stack.
#[cfg(test)]
pub(super) fn corner_option() -> Value {
    json!({ (OPTION): { "kind": "choice", "label": "Toasts", "default": CORNER, "choices": [
        { "value": "top", "label": "Top center" }, { "value": CORNER, "label": "Bottom right" }
    ] } })
}

#[cfg(test)]
mod tests {
    use super::{hang, max_toasts, more_line};
    use serde_json::json;

    #[test]
    fn the_cap_reads_numbers_and_choice_strings() {
        assert_eq!(max_toasts(Some(&json!(3))), Some(3));
        assert_eq!(max_toasts(Some(&json!("5"))), Some(5));
        assert_eq!(max_toasts(Some(&json!(0))), None);
        assert_eq!(max_toasts(Some(&json!("many"))), None);
        assert_eq!(max_toasts(None), None);
    }

    #[test]
    fn the_line_counts_what_made_room() {
        assert_eq!(more_line(0), None);
        assert_eq!(more_line(2).as_deref(), Some("+2 more in Needs you"));
    }
    use gpui::{Bounds, Pixels, Size, point, px, size};

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    fn view() -> Size<Pixels> {
        size(px(2560.0), px(1080.0))
    }

    fn card() -> Pixels {
        px(340.0)
    }

    #[test]
    fn the_stack_hangs_from_the_panes_top_centered_on_the_window_by_default() {
        let panes = [b(300.0, 60.0, 1000.0, 1000.0), b(1300.0, 60.0, 1260.0, 500.0), b(1300.0, 560.0, 1260.0, 500.0)];
        for position in [None, Some("top"), Some("something new")] {
            let at = hang(position, Some(panes[2]), &panes, view(), px(16.0), card()).expect("hangs");
            assert_eq!(at.left + at.width / 2.0, view().width / 2.0, "{position:?}: centered on the window, not the panes");
            assert_eq!((at.left, at.width), (px(300.0), px(1960.0)), "{position:?}: inside the panes, clear of the sidebar");
            assert!(at.top > px(60.0), "{position:?}: below the panes' top edge");
        }
    }

    #[test]
    fn a_wide_sidebar_on_a_narrow_window_centers_the_stack_on_the_panes() {
        // Window middle 400, panes 300..800: 100 px left of the middle, under a card's half.
        let narrow = size(px(800.0), px(600.0));
        let panes = [b(300.0, 40.0, 500.0, 560.0)];
        let at = hang(None, Some(panes[0]), &panes, narrow, px(16.0), card()).expect("hangs");
        assert_eq!((at.left, at.width), (px(300.0), px(500.0)));
    }

    #[test]
    fn pane_follows_the_focused_pane_and_corner_keeps_upstream_s_place() {
        let panes = [b(300.0, 60.0, 1000.0, 1000.0), b(1300.0, 560.0, 1260.0, 500.0)];
        let at = hang(Some("pane"), Some(panes[1]), &panes, view(), px(16.0), card()).expect("hangs");
        assert_eq!((at.left, at.width), (px(1300.0), px(1260.0)));
        assert!(at.top > px(560.0));
        assert_eq!(hang(Some("corner"), Some(panes[1]), &panes, view(), px(16.0), card()), None);
    }

    #[test]
    fn with_nothing_painted_yet_the_strip_is_the_window() {
        let at = hang(Some("pane"), None, &[], view(), px(16.0), card()).expect("hangs");
        assert_eq!((at.left, at.width, at.top), (px(0.0), view().width, px(16.0)));
    }
}
