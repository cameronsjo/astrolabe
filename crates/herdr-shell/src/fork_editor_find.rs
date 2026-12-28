//! FORK(find): `state.find(words, step)` on a mod's `EditorState` marks every place the words are at
//! and goes to one, with gpui-base's own search and none of its panel. Letters count in either case.
//! New words start at the first place on screen or below; `step` 1 and -1 go on and back, round the
//! ends. It returns `[which, how many]`, from 1; empty words end the search and return `[0, 0]`.

use gpui::{App, Entity};
use gpui_base::input::EditorState;

pub(crate) fn find(editor: &Entity<EditorState>, words: &str, step: i32, cx: &mut App) -> [usize; 2] {
    editor.update(cx, |state, cx| {
        if words.is_empty() {
            state.set_search_query("", true, cx);
            state.close_search(cx);
            return [0, 0];
        }
        state.set_search_query(words, true, cx);
        match step {
            0 => {
                // The one it starts at may be below the screen: back and on again brings it there.
                state.previous_search_match(cx);
                state.next_search_match(cx);
            }
            1.. => _ = state.next_search_match(cx),
            _ => _ = state.previous_search_match(cx),
        }
        let matcher = &state.search_session().matcher;
        [matcher.current().map_or(0, |at| at + 1), matcher.len()]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn finds_in_either_case_and_goes_round(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let (editor, cx) = cx.add_window_view(|window, cx| EditorState::new(window, cx).default_value("Cat dog\ncat (dog)\nCAT"));
        let mut go = |words: &str, step| cx.update(|_, cx| find(&editor, words, step, cx));
        assert_eq!(go("cat", 0), [1, 3]);
        assert_eq!(go("cat", 1), [2, 3]);
        assert_eq!(go("cat", 1), [3, 3]);
        assert_eq!(go("cat", 1), [1, 3]);
        assert_eq!(go("cat", -1), [3, 3]);
        // Asked again with nothing changed, it stays.
        assert_eq!(go("cat", 0), [3, 3]);
        assert_eq!(go("(dog)", 0), [1, 1]);
        assert_eq!(go("zebra", 0), [0, 0]);
        assert_eq!(go("zebra", 1), [0, 0]);
        assert_eq!(go("", 0), [0, 0]);
        assert!(!editor.read_with(cx, |state, _| state.search_session().is_active()));
    }
}
