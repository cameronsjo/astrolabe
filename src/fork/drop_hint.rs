//! FORK(drag-files): what a pane says while files dragged from a list can be dropped on it. Every pane that
//! takes them says so, and the one under the pointer stands out. The rules are in docs/fork/interactions.md § Drag.

use gpui::{App, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::FluentBuilder, px};
use herdr_shell::DraggedPaths;

use super::tokens;

/// What letting go here would do, in words, and whether the pointer is here.
type Over = Option<(SharedString, bool)>;

/// Lies over a pane that is `.relative()` and takes `DraggedPaths` itself: this only draws, and lets every press
/// through. `says` is asked while nothing is said yet; None for files the pane won't take.
pub fn drop_hint(
    id: impl Into<ElementId>,
    says: impl Fn(&DraggedPaths) -> Option<String> + 'static,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let over = window.use_keyed_state(id, cx, |_, _| Over::None);
    // Without the drag the last one's words mean nothing; the next one's first move says them anew.
    if !cx.has_active_drag() {
        over.update(cx, |over, _| *over = None);
    }
    let shown = over.read(cx).clone();
    div()
        .absolute()
        .inset_0()
        .on_drag_move::<DraggedPaths>(move |ev, _, cx| {
            let words = over.read(cx).as_ref().map(|(words, _)| words.clone()).or_else(|| says(ev.drag(cx)).map(SharedString::from));
            let now = words.map(|words| (words, ev.bounds.contains(&ev.event.position)));
            over.update(cx, |over, cx| {
                if *over != now {
                    *over = now;
                    cx.notify();
                }
            });
        })
        .children(shown.map(|(words, here)| {
            let color = |name| crate::settings::color(name);
            div()
                .absolute()
                .inset(px(6.))
                .flex()
                .justify_center()
                .pt(px(22.))
                .px(px(12.))
                .rounded(tokens::radius::CONTROL)
                .border_2()
                .text_size(tokens::text::TITLE)
                .bg(color(if here { "raised" } else { "background" }).opacity(0.93))
                .text_color(color(if here { "foreground" } else { "dim" }))
                .border_color(color(if here { "foreground" } else { "border" }))
                .when(!here, |el| el.border_dashed())
                .debug_selector(move || if here { "drop-here" } else { "drop-there" }.into())
                .child(words)
        }))
}
