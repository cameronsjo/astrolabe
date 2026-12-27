//! FORK(drag-files): what a pane says while files dragged from a list can be dropped on it. Every pane that
//! takes them says so, and the one under the pointer stands out. The rules are in docs/fork/interactions.md § Drag.

use gpui::{App, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::FluentBuilder, px};
use herdr_shell::DraggedPaths;

use super::tokens;

/// How many files are over the window, and whether they are over this pane.
type Over = Option<(usize, bool)>;

/// Lies over a pane that is `.relative()` and takes `DraggedPaths` itself: this only draws, and lets every press through.
pub fn drop_hint(
    id: impl Into<ElementId>,
    takes: impl Fn(&DraggedPaths) -> bool + 'static,
    words: fn(usize) -> String,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let over = window.use_keyed_state(id, cx, |_, _| Over::None);
    // Without the drag the last one's place means nothing; the next one's first move says it anew.
    if !cx.has_active_drag() {
        over.update(cx, |over, _| *over = None);
    }
    let shown = *over.read(cx);
    div()
        .absolute()
        .inset_0()
        .on_drag_move::<DraggedPaths>(move |ev, _, cx| {
            let paths = ev.drag(cx);
            let now = takes(paths).then(|| (paths.paths.len(), ev.bounds.contains(&ev.event.position)));
            over.update(cx, |over, cx| {
                if *over != now {
                    *over = now;
                    cx.notify();
                }
            });
        })
        .children(shown.map(|(n, here)| {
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
                .child(SharedString::from(words(n)))
        }))
}
