//! FORK(astrolabe-session): the chat's motion, on the shared tokens (`fork::tokens`).
//! A row the agent adds while the pane is open fades in and rises 4 px; a step the
//! person opens fades its body in. Nothing moves on the first load, on a reconnect's
//! backlog, or for the person's own message (sending is a keyboard action).

use std::time::Instant;

use super::*;

/// A batch of more new rows than this is a backlog, not a live reply: it appears still.
const LIVE_BATCH: usize = 4;
/// How long a new row or opened step is drawn through its animation. Longer than
/// the animation, so it finishes; short enough that scrolling back doesn't replay it.
const SETTLE: Duration = Duration::from_millis(400);

/// What moves in the chat right now.
#[derive(Default)]
pub(super) struct ChatMotion {
    /// Rows added while the pane was open, by row key, and when. Keyed by row, not
    /// index, so a row that reshapes or shifts never inherits another's fade.
    fresh: Vec<(String, Instant)>,
    /// The step the person last opened, and when.
    opened: Option<(String, Instant)>,
}

impl ChatMotion {
    /// Notes the rows `keys` (those at `old..new`) as just added, unless they are the
    /// first load or a backlog.
    pub(super) fn rows_added(&mut self, old: usize, new: usize, keys: impl IntoIterator<Item = String>) {
        let now = Instant::now();
        self.fresh.retain(|(_, at)| now.duration_since(*at) < SETTLE);
        if old == 0 || new <= old || new - old > LIVE_BATCH {
            return;
        }
        self.fresh.extend(keys.into_iter().map(|key| (key, now)));
    }

    /// Forgets every new row and opened step (the list was rebuilt).
    pub(super) fn reset(&mut self) {
        self.fresh.clear();
        self.opened = None;
    }

    pub(super) fn is_fresh(&self, row_key: &str) -> bool {
        self.fresh.iter().any(|(key, at)| key == row_key && at.elapsed() < SETTLE)
    }

    pub(super) fn opened(&mut self, row_key: &str) {
        self.opened = Some((row_key.to_owned(), Instant::now()));
    }

    pub(super) fn just_opened(&self, row_key: &str) -> bool {
        self.opened.as_ref().is_some_and(|(key, at)| key == row_key && at.elapsed() < SETTLE)
    }
}

impl SessionView {
    /// Opens or closes a step, and remembers an opening so its body fades in.
    pub(super) fn toggle_step(&mut self, ix: usize, row_key: &str, default_open: bool, has_active_nested: bool) {
        self.store.toggle_row(row_key, default_open, has_active_nested);
        if self.store.is_row_open(row_key, default_open, has_active_nested) {
            self.motion.opened(row_key);
        }
        if ix < self.rendered_row_count {
            self.list_state.splice(ix..ix + 1, 1);
        }
    }

    /// A step's body, fading in if the person just opened it.
    pub(super) fn step_body_for(&self, row_key: &str, body: gpui::Div) -> AnyElement {
        if self.motion.just_opened(row_key) {
            tokens::unfold(body, ElementId::Name(format!("as-unfold-{row_key}").into())).into_any_element()
        } else {
            body.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ChatMotion;

    #[test]
    fn only_live_rows_arrive() {
        let mut m = ChatMotion::default();
        let keys = |r: std::ops::Range<usize>| r.map(|ix| format!("text:{ix}")).collect::<Vec<_>>();
        m.rows_added(0, 30, keys(0..30));
        assert!(!m.is_fresh("text:29"), "the first load appears still");
        m.rows_added(30, 31, keys(30..31));
        assert!(m.is_fresh("text:30"), "a live reply arrives");
        assert!(!m.is_fresh("text:29"), "only the new row");
        m.rows_added(31, 40, keys(31..40));
        assert!(!m.is_fresh("text:35"), "a backlog appears still");
        m.rows_added(40, 39, keys(39..39));
        assert!(m.is_fresh("text:30"), "a shrink adds nothing and keeps what is settling");
        m.opened("a");
        m.reset();
        assert!(!m.is_fresh("text:30"));
        assert!(!m.just_opened("a"), "a rebuild forgets the opened step too");
    }

    #[test]
    fn only_the_step_just_opened_unfolds() {
        let mut m = ChatMotion::default();
        m.opened("a");
        assert!(m.just_opened("a"));
        assert!(!m.just_opened("b"));
    }
}
