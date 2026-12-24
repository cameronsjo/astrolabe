//! FORK(astrolabe-chat): the chat on a track, drawn when the theme names the look (`fork::look`): one
//! line in the project's color down the left, a stop on it for each thing you said and each step the
//! agent took, the star where it waits for you, and what comes next at its end. The words, buttons
//! and approval cards are the same ones the plain chat draws.

use super::*;
use crate::fork::look::{self, Look, StepAt, Stop};

/// How many steps of the plan the header has room for, at most.
const HEADER_STEPS: usize = 5;
/// What a named step needs, and what the rest of the header takes.
const STEP_ROOM: f32 = 76.;
const HEADER_REST: f32 = 300.;

impl SessionView {
    pub(super) fn render_on_track(&mut self, ix: usize, look: Look, row: TimelineRow, arrives: bool, cx: &mut Context<Self>) -> AnyElement {
        let last = ix + 1 == self.store.timeline_len();
        let arrive_id = ElementId::Name(format!("as-arrive-{}", row.row_key()).into());
        let (stop, top) = self.stop_of(&row);
        let (above, content) = match row {
            TimelineRow::User { block_index, .. } => (10., self.render_asked(block_index, cx)),
            TimelineRow::AssistantText { block_index, .. } => (
                4.,
                div()
                    .w_full()
                    .text_size(look::SAID)
                    .line_height(look::SAID_LINE)
                    .child(self.render_assistant_text(block_index, cx))
                    .into_any_element(),
            ),
            TimelineRow::Approval { block_index, .. } => (6., self.render_approval_block(block_index)),
            other => (2., self.render_row_content(ix, other, cx)),
        };
        let content = div().w_full().pt(px(above)).pb(px(2.)).child(content);
        let content = if arrives { tokens::arrive(content.relative(), arrive_id).into_any_element() } else { content.into_any_element() };
        // Only the words arrive: the line stands still, or it would break for a moment.
        let on = |stop: Stop, top: f32, first: bool, content: AnyElement| {
            div()
                .relative()
                .w_full()
                .pl(look::TRACK)
                .pr(px(20.))
                .child(look::track(look, stop, top, first))
                .child(content)
        };
        let next = last.then(|| self.next_step()).flatten();
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(on(stop, top, ix == 0, content))
            .when_some(next, |el, name| {
                let words = div()
                    .h(px(30.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .text_size(tokens::text::BODY)
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).child("Next"))
                    .child(div().flex_1().min_w(px(0.)).truncate().text_color(crate::settings::color("dim")).child(SharedString::from(name)));
                el.child(on(Stop::Next, 15., false, words.into_any_element()))
            })
            .into_any_element()
    }

    /// What stands beside a row, and how far down its first line's middle is.
    fn stop_of(&self, row: &TimelineRow) -> (Stop, f32) {
        let node = |ix: usize| match self.store.blocks.get(ix).map(|b| &b.kind) {
            Some(BlockKind::ToolCall(node)) => Some(node),
            _ => None,
        };
        match row {
            TimelineRow::User { .. } => (Stop::You, 22.),
            TimelineRow::AssistantText { .. } | TimelineRow::TurnEnd { .. } => (Stop::Pass, 0.),
            TimelineRow::ToolCall { block_index, .. } => match node(*block_index) {
                Some(n) if n.approval_id.is_some() && n.approval_status.is_none() => (Stop::Held, 15.),
                Some(n) if matches!(n.name.as_str(), "Task" | "Agent") => (Stop::Branch, 15.),
                _ => (Stop::Step, 15.),
            },
            TimelineRow::Approval { block_index, .. } => match self.store.blocks.get(*block_index).map(|b| &b.kind) {
                Some(BlockKind::Approval { resolved: None, refused: None, .. }) => (Stop::Held, 24.),
                _ => (Stop::Step, 15.),
            },
            TimelineRow::Thinking { .. } | TimelineRow::ActivityGroup { .. } | TimelineRow::SystemNotice { .. } => (Stop::Step, 15.),
        }
    }

    /// What you said: heavier than the answer, with when you said it.
    fn render_asked(&self, block_index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(block) = self.store.blocks.get(block_index) else {
            return div().into_any_element();
        };
        let BlockKind::User { text, optimistic, .. } = &block.kind else {
            return div().into_any_element();
        };
        let when = self.store.sent_at(block.id).and_then(look::clock);
        let words = div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(look::ASKED)
                    .line_height(look::SAID_LINE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(text.clone())),
            )
            .when_some(when, |el, when| {
                el.child(
                    div()
                        .flex_none()
                        .text_size(tokens::text::META)
                        .line_height(look::SAID_LINE)
                        .text_color(crate::settings::color("dim"))
                        .child(when),
                )
            });
        let copy = (!*optimistic).then_some(block_index);
        let pending = optimistic.then_some("Sending…");
        self.with_message_actions(block.id, copy, pending, false, div().w_full().flex().flex_col().child(words), cx)
    }

    /// The first step of the plan not started yet, in words.
    fn next_step(&self) -> Option<String> {
        self.store.plan.todos.iter().find(|t| step_at(&t.status) == StepAt::Todo).map(|t| vis(&t.content))
    }

    /// The plan as the header's line of steps, as many as the pane has room to name.
    pub(super) fn render_header_steps(&self, look: Look) -> Option<gpui::Div> {
        let steps: Vec<(String, StepAt)> = self.store.plan.todos.iter().map(|t| (vis(&t.content), step_at(&t.status))).collect();
        let width = f32::from(self.list_state.viewport_bounds().size.width);
        let room = header_room(width);
        if steps.is_empty() || room < 2 {
            return None;
        }
        let at: Vec<StepAt> = steps.iter().map(|(_, at)| *at).collect();
        let shown = look::window_of(&at, room);
        Some(look::step_line(look, &steps[shown], self.store.waiting_on_approval()))
    }
}

/// How many steps a pane `width` wide can name; all of them before it has been measured.
fn header_room(width: f32) -> usize {
    if width <= 0. {
        return HEADER_STEPS;
    }
    (((width - HEADER_REST) / STEP_ROOM).max(0.) as usize).min(HEADER_STEPS)
}

fn step_at(status: &str) -> StepAt {
    match status {
        "completed" | "done" => StepAt::Done,
        "in_progress" => StepAt::Now,
        _ => StepAt::Todo,
    }
}

/// The files a group of reads names, for the line beside "Read 3 files": at most three, then how many more.
pub(super) fn named_files<'a>(targets: impl IntoIterator<Item = &'a str>) -> String {
    let mut names: Vec<&str> = Vec::new();
    for target in targets {
        let name = target.trim_end_matches('/').rsplit('/').next().unwrap_or(target);
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    let more = names.len().saturating_sub(3);
    names.truncate(3);
    let shown = vis(&names.join(", "));
    if more > 0 { format!("{shown} and {more} more") } else { shown }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_named_once_and_counted_past_three() {
        assert_eq!(named_files(["src/retry.rs", "client.rs", "a/client.rs"]), "retry.rs, client.rs");
        assert_eq!(named_files(["a", "b", "c", "d", "e"]), "a, b, c and 2 more");
        assert_eq!(named_files([]), "");
        assert!(!named_files(["a\u{202e}b"]).contains('\u{202e}'));
    }

    #[test]
    fn a_narrow_pane_names_fewer_steps() {
        assert_eq!([header_room(0.), header_room(280.), header_room(460.), header_room(900.)], [5, 0, 2, 5]);
    }
}
