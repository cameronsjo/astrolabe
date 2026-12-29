//! FORK(astrolabe-chat): the bubbles a chat's words sit in: yours on the right in the project's color, the agent's on the left.

use super::*;
use crate::fork::look::{self, Look};

/// The widest a line of words runs, so it stays easy to read in a wide pane.
const WORDS_WIDTH: f32 = 680.;
/// How far a step's line starts in from the bubbles' edge.
pub(super) const STEP_INSET: f32 = 10.;

/// Who says what a bubble holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    You,
    Agent,
}

/// One bubble around `words`, on its side of a column. `wide`: it holds code or a table, which gets the pane's width.
pub(super) fn bubble(side: Side, look: Option<Look>, wide: bool, words: AnyElement) -> gpui::Div {
    let fill = match side {
        Side::You => look.map_or_else(|| crate::settings::color("accent"), |look| look.hue).opacity(0.24),
        Side::Agent => crate::settings::color("foreground").opacity(0.07),
    };
    let bubble = div().min_w(px(0.)).px(px(16.)).py(px(9.)).rounded(look::BUBBLE).bg(fill).text_color(crate::settings::color("foreground")).child(words);
    let row = div().w_full().flex().flex_row();
    // The empty side is at least this wide, so whose bubble it is shows before its color does.
    let row = match side {
        Side::You => row.justify_end().pl(gpui::relative(0.14)),
        Side::Agent if wide => row,
        Side::Agent => row.pr(gpui::relative(0.14)),
    };
    row.child(if wide { bubble.w_full() } else { bubble.max_w(px(WORDS_WIDTH)) })
}

/// Whether an answer holds a code block or a table.
pub(super) fn needs_width(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("```") || line.starts_with("~~~") || (line.starts_with('|') && line.trim_end().ends_with('|'))
    })
}

#[cfg(test)]
mod tests {
    use super::needs_width;

    #[test]
    fn code_and_tables_get_the_panes_width() {
        assert!(needs_width("Run this:\n\n```sh\nls\n```"));
        assert!(needs_width("- so\n  ```\n  a\n  ```"));
        assert!(needs_width("| a | b |\n|---|---|"));
        assert!(!needs_width("Use `ls | wc`.\n|x| is a size, not a table"));
    }
}
