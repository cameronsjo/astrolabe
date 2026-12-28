//! FORK(say): runs `voice.listen` (`crate::fork::voice`, docs/fork/say-it.md).

use super::*;
use crate::fork::voice;

/// Where a window opened `at: "top"` hangs: `offset` under the window's top edge, as a popup does,
/// or, when `offset` is negative, that far above its bottom edge.
pub(super) fn hang(room: Pixels, height: Pixels, offset: Pixels) -> Pixels {
    if offset < px(0.0) { room - height + offset } else { offset }
}

impl AppWindow {
    pub(super) fn fork_say(&mut self, a: &Value, person: bool, cx: &mut Context<Self>) {
        // The microphone is the person's to turn on: a key, the bar's button, the palette.
        if !person {
            return self.fail("voice.listen: only the person can turn the microphone on");
        }
        match voice::asked(a) {
            Some(Some(ask)) => voice::listen(ask, cx),
            Some(None) => voice::stop(),
            None => return self.fail("voice.listen needs on: false, or on: true with ear"),
        }
        self.answer(Ok(json!({ "ok": true })));
    }
}

#[cfg(test)]
mod tests {
    use super::hang;
    use gpui::px;

    #[test]
    fn a_window_hangs_from_the_top_or_stands_on_the_bottom() {
        assert_eq!(hang(px(800.0), px(100.0), px(88.0)), px(88.0));
        assert_eq!(hang(px(800.0), px(100.0), px(-24.0)), px(676.0));
    }
}
