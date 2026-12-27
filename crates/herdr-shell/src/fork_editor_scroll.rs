//! FORK(files-remember): how far down an `EditorState` is scrolled, read and set, so a file opens where it was left.

use gpui::{App, Entity};
use gpui_base::input::EditorState;

/// Pixels from the top. `to`: goes there, or to the end when the text is shorter; it is there after the next layout.
pub(crate) fn scroll_y(editor: &Entity<EditorState>, to: Option<f64>, cx: &mut App) -> f64 {
    editor.update(cx, |state, cx| {
        if let Some(to) = to {
            state.set_scroll_y_f64(-to, cx);
        }
        (-state.scroll_y_f64()).max(0.)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, IntoElement, Render, Styled as _, Window, px, size};
    use gpui::{ParentElement as _, VisualTestContext, div};
    use gpui_base::input::Editor;

    struct Code(Entity<EditorState>);
    impl Render for Code {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(Editor::new(&self.0).size_full())
        }
    }

    #[gpui::test]
    fn goes_down_and_no_further_than_the_text(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        cx.update(gpui_base::init);
        let text = "line\n".repeat(200);
        let (code, cx) = cx.add_window_view(|window, cx| Code(cx.new(|cx| EditorState::new(window, cx).default_value(text))));
        cx.simulate_resize(size(px(300.), px(200.)));
        let editor = code.read_with(cx, |code, _| code.0.clone());
        let mut go = |to| {
            let draw = |cx: &mut VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
            draw(cx);
            cx.update(|_, cx| scroll_y(&editor, to, cx));
            draw(cx);
            draw(cx);
            cx.update(|_, cx| scroll_y(&editor, None, cx))
        };
        assert_eq!(go(None), 0.);
        assert_eq!(go(Some(300.)), 300.);
        let end = go(Some(1e9));
        assert!(end > 300. && end < 1e6, "{end}");
        assert_eq!(go(Some(0.)), 0.);
    }
}
