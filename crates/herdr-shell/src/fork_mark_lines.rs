//! FORK(mark-lines): `state.mark_lines(ranges, color)` on a mod's `EditorState` puts a bar beside the
//! numbers of the lines a diff changed, and a small mark where it only took lines away. `ranges` are
//! `[start, count]` pairs as a diff's hunk header gives them: the first line (from 1) and how many,
//! or, with none, the line the removed ones came after.

use std::{cell::RefCell, collections::HashMap};

use gpui::{App, Entity, EntityId, Hsla, WeakEntity};
use gpui_base::input::{EditorState, GutterDecoration, GutterDecorationCollection, RopeExt as _};

thread_local! {
    /// Each editor's marks, so a second call replaces the first's.
    static MARKS: RefCell<HashMap<EntityId, (WeakEntity<EditorState>, GutterDecorationCollection)>> = RefCell::default();
}

/// The most ranges one editor takes; the rest are left out.
const MOST: usize = 5_000;

pub(crate) fn mark(editor: &Entity<EditorState>, ranges: &[(usize, usize)], color: Hsla, cx: &mut App) {
    let decorations = {
        let text = editor.read(cx).text();
        let lines = text.lines_len();
        ranges
            .iter()
            .take(MOST)
            .filter_map(|&(start, count)| {
                let range = if count == 0 {
                    // After the last line there is no next one to stand before.
                    let at = match start.cmp(&lines) {
                        std::cmp::Ordering::Less => text.line_start_offset(start),
                        std::cmp::Ordering::Equal => text.len(),
                        std::cmp::Ordering::Greater => return None,
                    };
                    at..at
                } else {
                    let first = start.checked_sub(1).filter(|first| *first < lines)?;
                    let last = first.saturating_add(count - 1).min(lines - 1);
                    text.line_start_offset(first)..text.line_end_offset(last)
                };
                Some(GutterDecoration::new(range).with_color(color))
            })
            .collect::<Vec<_>>()
    };
    let known = MARKS.with_borrow_mut(|marks| {
        marks.retain(|_, (editor, _)| editor.upgrade().is_some());
        marks.get(&editor.entity_id()).map(|(_, marks)| marks.clone())
    });
    if let Some(marks) = known {
        marks.set(decorations, cx);
        return;
    }
    let marks = editor.update(cx, |state, cx| state.create_gutter_decorations_collection(decorations, cx));
    MARKS.with_borrow_mut(|all| all.insert(editor.entity_id(), (editor.downgrade(), marks)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn marks_cover_the_lines_and_a_second_call_replaces_them(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let (editor, cx) = cx.add_window_view(|window, cx| EditorState::new(window, cx).default_value("one\ntwo\n\nfour"));
        let ranges = |ranges: &[(usize, usize)], cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                mark(&editor, ranges, gpui::red(), cx);
                MARKS.with_borrow(|all| all[&editor.entity_id()].1.clone()).get_ranges(cx)
            })
        };
        assert_eq!(ranges(&[(1, 2), (4, 1)], cx), [0..7, 9..13]);
        // Removed lines leave a mark after the line they followed: the first, none, the last.
        assert_eq!(ranges(&[(1, 0), (0, 0), (4, 0)], cx), [4..4, 0..0, 13..13]);
        // Longer than the text (it was cut), past its end, and no line at all.
        assert_eq!(ranges(&[(2, 900), (40, 2), (0, 3), (5, 0)], cx), [4..13]);
        assert!(ranges(&[], cx).is_empty());
    }
}
