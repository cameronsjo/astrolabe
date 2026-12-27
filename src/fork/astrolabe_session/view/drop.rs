//! FORK(drag-files): files dragged from a list onto Chat become mentions in the message being written.

use super::super::mentions::dropped_mentions;
use super::*;
use herdr_shell::DraggedPaths;

pub(super) fn hint(window: &mut Window, cx: &mut App) -> impl IntoElement {
    let says = |paths: &DraggedPaths| {
        let n = paths.paths.len();
        dropped_mentions(paths, None).map(|_| if n == 1 { "Mention it in your message".to_owned() } else { format!("Mention {n} files in your message") })
    };
    crate::fork::drop_hint::drop_hint("drop-hint", says, window, cx)
}

impl SessionView {
    /// Types a mention of each file dropped at the cursor; false when one can't be. Nothing is sent.
    pub(in crate::fork::astrolabe_session) fn mention_dropped(&mut self, dropped: &DraggedPaths, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mentions) = dropped_mentions(dropped, self.store.plan.cwd.as_deref()) else { return false };
        self.composer.update(cx, |input, cx| {
            let (text, at) = (input.value(), input.cursor());
            let apart = text[..at].chars().next_back().is_none_or(char::is_whitespace);
            input.insert(if apart { mentions } else { format!(" {mentions}") }, window, cx);
            input.focus(window, cx);
        });
        self.store.composer_draft = self.composer.read(cx).value().to_string();
        cx.notify();
        true
    }

    #[cfg(test)]
    pub(in crate::fork::astrolabe_session) fn draft(&self) -> &str {
        &self.store.composer_draft
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Render, VisualTestContext, point};

    /// A row to drag, over a Chat.
    struct Both(Vec<String>, Entity<SessionView>);
    impl Render for Both {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let paths = DraggedPaths { paths: self.0.clone(), on: None };
            div()
                .size_full()
                .child(div().id("row").h(px(30.)).on_drag(paths, |_, _, _, cx| cx.new(|_| gpui::Empty)))
                .child(div().h(px(500.)).child(self.1.clone()))
        }
    }

    #[gpui::test]
    fn files_dropped_on_chat_are_mentioned_at_the_cursor(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let (both, cx) = cx.add_window_view(|window, cx| {
            let chat = cx.new(|cx| SessionView::new("s".into(), window, cx));
            chat.update(cx, |chat, _| chat.store.plan.cwd = Some("/r/app".into()));
            Both(vec!["/r/app/src/a.rs".into(), "/r/app/my notes.md".into()], chat)
        });
        let chat = both.read_with(cx, |both, _| both.1.clone());
        let draw = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        let drag = |cx: &mut VisualTestContext, to: f32| {
            draw(cx);
            cx.simulate_mouse_down(point(px(20.), px(10.)), gpui::MouseButton::Left, Default::default());
            for y in [20., to, to + 1.] {
                cx.simulate_mouse_move(point(px(40.), px(y)), gpui::MouseButton::Left, Default::default());
                draw(cx);
            }
            // Chat says so while they are held, and stands out only under the pointer.
            let (here, there) = (cx.debug_bounds("drop-here").is_some(), cx.debug_bounds("drop-there").is_some());
            assert_eq!((here, there), (to > 30., to <= 30.));
            cx.simulate_mouse_up(point(px(40.), px(to + 1.)), gpui::MouseButton::Left, Default::default());
            draw(cx);
            assert!(cx.debug_bounds("drop-here").is_none() && cx.debug_bounds("drop-there").is_none());
        };
        let draft = |cx: &mut VisualTestContext| chat.read_with(cx, |chat, cx| (chat.store.composer_draft.clone(), chat.composer.read(cx).value().to_string()));
        chat.update_in(cx, |chat, window, cx| chat.composer.update(cx, |input, cx| input.insert("Look at", window, cx)));
        drag(cx, 25.); // let go over the row: nothing
        assert_eq!(draft(cx).1, "Look at");
        drag(cx, 200.);
        let said = "Look at @src/a.rs @\"my notes.md\" ".to_owned();
        assert_eq!(draft(cx), (said.clone(), said.clone()));
        // The keyboard is in the message, after what was typed, and nothing was sent.
        cx.simulate_input("please");
        assert_eq!(draft(cx).1, format!("{said}please"));
        assert!(chat.read_with(cx, |chat, _| chat.store.queued_messages.is_empty()));
    }
}
