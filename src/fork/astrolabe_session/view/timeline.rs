//! FORK(astrolabe-session): Chat timeline rows: user and agent text, thinking, activity groups, approvals, notices.

use super::*;
use crate::fork::astrolabe_question::{KIND as QUESTION, Said};
use crate::fork::look;
use super::bubble::{self, Side, bubble, needs_width};
use super::rows::{StepState, activity_summary, step_body, step_detail, step_mark, step_row, tool_title};

impl SessionView {
    // --- Chat timeline row renderer ---

    pub(super) fn render_timeline_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.store.timeline_row(ix).cloned() else {
            return div().into_any_element();
        };

        // The person's own message appears at once; what the agent adds arrives.
        let arrives = !matches!(row, TimelineRow::User { .. }) && self.motion.is_fresh(row.row_key());
        let arrive_id = ElementId::Name(format!("as-arrive-{}", row.row_key()).into());
        // Words sit in bubbles; what the agent did on the way is a quiet line between them.
        let said = matches!(row, TimelineRow::User { .. } | TimelineRow::AssistantText { .. });
        let next = (self.look.is_some() && ix + 1 == self.store.timeline_len()).then(|| self.render_next_step()).flatten();
        let content = self.render_row_content(ix, row, cx);
        let line = div().w_full().px(px(16.)).pt(px(if ix == 0 { 12. } else { 2. })).pb(px(2.));
        let line = line.when(!said, |d| d.pl(px(16. + bubble::STEP_INSET))).child(content);
        let line = if arrives { tokens::arrive(line.relative(), arrive_id).into_any_element() } else { line.into_any_element() };
        match next {
            None => line,
            Some(next) => div().w_full().child(line).child(div().w_full().px(px(16. + bubble::STEP_INSET)).child(next)).into_any_element(),
        }
    }

    /// One row's own content, without its place in the list.
    pub(super) fn render_row_content(&mut self, ix: usize, row: TimelineRow, cx: &mut Context<Self>) -> AnyElement {
        match row {
            TimelineRow::User { block_index, .. } => self.render_user_block(block_index, cx),
            TimelineRow::AssistantText { block_index, .. } => self.render_assistant_text(block_index, cx),
            TimelineRow::Thinking { row_key, block_index } => self.render_thinking_block(ix, &row_key, block_index, cx),
            TimelineRow::ActivityGroup { row_key, preceding_thinking, tool_indices } => {
                self.render_activity_group(ix, &row_key, preceding_thinking, &tool_indices, cx)
            }
            TimelineRow::ToolCall { row_key, block_index } => self.render_tool_call_block(ix, &row_key, block_index, cx),
            TimelineRow::Approval { block_index, .. } => self.render_approval_block(block_index, cx),
            TimelineRow::SystemNotice { row_key, block_index } => self.render_system_notice(ix, &row_key, block_index, cx),
            TimelineRow::Hooks { row_key, first, end } => self.render_hooks(ix, &row_key, first..end, cx),
            TimelineRow::TurnEnd { block_index, .. } => self.render_turn_end(block_index),
        }
    }

    pub(super) fn render_user_block(&self, block_index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(block) = self.store.blocks.get(block_index) else {
            return div().into_any_element();
        };
        let BlockKind::User { text, optimistic, .. } = &block.kind else {
            return div().into_any_element();
        };
        let words = div().text_size(look::said()).line_height(look::said_line()).child(self.find_in_text(block, text, cx));
        let message = div().w_full().flex().flex_col().gap(px(2.)).child(bubble(Side::You, self.look, false, words.into_any_element()));
        let copy = (!*optimistic).then_some(block_index);
        let note = if *optimistic { Some("Sending…".to_owned()) } else { self.store.sent_at(block.id).and_then(look::clock) };
        self.with_message_actions(block.id, copy, note, true, message, cx)
    }

    pub(super) fn render_assistant_text(&mut self, block_index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(block) = self.store.blocks.get(block_index) else {
            return div().into_any_element();
        };
        let block_id = block.id;
        let BlockKind::AssistantText { chunks, text, complete, .. } = &block.kind else {
            return div().into_any_element();
        };
        // A block with no words (yet) is no bubble.
        if text.trim().is_empty() {
            return div().into_any_element();
        }
        let wide = needs_width(text);
        let has_copy = *complete && !text.trim().is_empty();
        // FORK(text-look): the look picked in the Doc pane's Aa menu, when chat follows it.
        let style = self.text_look.as_ref().map_or_else(|| crate::fork::look::said_style(cx), |look| look.style(cx));

        let mut container = div().min_w(px(0.)).flex().flex_col().gap(px(4.)).text_size(look::said()).line_height(look::said_line());
        if let Some(look) = &self.text_look {
            container = look.frame(container).gap(TextLook::block_gap(&style, px(4.)));
        }
        // A finished message's last paragraph is as settled as the others, so it is kept like them.
        let last = find::last_piece(block, chunks, *complete);
        let writing = if last.is_some() { String::new() } else { strip_invisible(&chunks.streaming) };
        let pieces = chunks.completed.iter().map(|chunk| ((block_id, chunk.index, chunk.hash), chunk.text.as_str()));
        for (key, text) in pieces.chain(last) {
            let state = cached_markdown_entity(
                &mut self.markdown_cache,
                &mut self.markdown_cache_order,
                key,
                text,
                cx,
            );
            let view = TextView::new(&state)
                .style(style.clone())
                .shared_code_block_highlighter(CODE_BLOCK_HIGHLIGHTER.clone())
                .scrollable(false)
                .selectable(true)
                .markdown_raw_html(false)
                .on_link_click(open_link);
            container = container.child(self.find.in_markdown(key, &state, view, cx));
        }
        if !writing.trim().is_empty() {
            container = container.child(
                TextView::markdown(ElementId::Name(format!("as-stream-{block_id}").into()), writing)
                    .style(style)
                    .scrollable(false)
                    .selectable(true)
                    .markdown_raw_html(false)
                    .on_link_click(open_link),
            );
        }
        let copy = has_copy.then_some(block_index);
        let message = div().w_full().flex().flex_col().gap(px(2.)).child(bubble(Side::Agent, self.look, wide, container.into_any_element()));
        self.with_message_actions(block_id, copy, None, false, message, cx)
    }

    pub(super) fn render_thinking_block(&self, ix: usize, row_key: &str, block_index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(block) = self.store.blocks.get(block_index) else {
            return div().into_any_element();
        };
        let BlockKind::Thinking { text, duration_ms, complete, .. } = &block.kind else {
            return div().into_any_element();
        };
        let dim = crate::settings::color("dim");

        let open = self.store.is_row_open(row_key, false, false);
        let label = match (complete, duration_ms) {
            (true, Some(ms)) if *ms < 1000 => "Thought briefly".into(),
            (true, Some(ms)) => format!("Thought for {}s", (*ms + 500) / 1000),
            (true, None) => "Thought".into(),
            (false, _) => "Thinking…".into(),
        };
        let state = if *complete { StepState::Quiet } else { StepState::Working };
        let key_owned = row_key.to_owned();

        div()
            .w_full()
            .flex()
            .flex_col()
            .child(
                step_row(ElementId::Name(format!("as-think-{row_key}").into()), open, true, label.into(), state)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_step(ix, &key_owned, false, false);
                        cx.notify();
                    }))
                    .child(step_mark(state)),
            )
            .when(open && !text.is_empty(), |d| {
                d.child(self.step_body_for(row_key, step_body().text_size(tokens::text::META).text_color(dim).child(SharedString::from(strip_invisible(text)))))
            })
            .into_any_element()
    }

    pub(super) fn render_activity_group(
        &self,
        ix: usize,
        row_key: &str,
        preceding_thinking: Option<usize>,
        tool_indices: &[usize],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dim = crate::settings::color("dim");

        let open = self.store.is_row_open(row_key, false, false);
        let nodes: Vec<&ToolCallNode> = tool_indices
            .iter()
            .filter_map(|&idx| match self.store.blocks.get(idx).map(|b| &b.kind) {
                Some(BlockKind::ToolCall(node)) => Some(node),
                _ => None,
            })
            .collect();
        let active = nodes.iter().any(|n| !n.complete);
        let state = if active { StepState::Working } else { StepState::Done };
        let label = activity_summary(nodes.iter().map(|n| n.name.as_str()));
        let key_owned = row_key.to_owned();

        let mut group = div().w_full().flex().flex_col().child(
            step_row(ElementId::Name(format!("as-grp-{row_key}").into()), open, true, label.into(), state)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_step(ix, &key_owned, false, false);
                    cx.notify();
                }))
                .when(self.look.is_some(), |d| {
                    d.child(step_detail(plan_line::named(&nodes)))
                })
                .child(step_mark(state)),
        );

        if open {
            let mut body = step_body();
            if let Some(tidx) = preceding_thinking {
                if let Some(BlockKind::Thinking { text, .. }) = self.store.blocks.get(tidx).map(|b| &b.kind) {
                    if !text.is_empty() {
                        body = body.child(div().text_size(tokens::text::META).text_color(dim).child(SharedString::from(strip_invisible(text))));
                    }
                }
            }
            for node in nodes {
                let (_, title) = tool_title(&node.name, &node.target_summary().unwrap_or_default());
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .h(px(22.))
                        .child(div().flex_1().min_w(px(0.)).truncate().text_size(tokens::text::META).text_color(dim).child(SharedString::from(title)))
                        .child(step_mark(StepState::of_tool(node))),
                );
            }
            group = group.child(self.step_body_for(row_key, body));
        }

        group.into_any_element()
    }


    /// A question's row: its card while it waits, then what it was and how it ended.
    fn render_question(&self, id: &str, title: Option<&str>, resolved: Option<&str>, cx: &Context<Self>) -> AnyElement {
        let Some(decision) = resolved else {
            return crate::fork::astrolabe_question::in_chat(id);
        };
        let (dim, ink) = (crate::settings::color("dim"), crate::settings::color("foreground"));
        let (end, answer) = question_end(decision, crate::fork::astrolabe_question::said(id));
        let asked = title.map_or_else(|| "Asked you a question".to_owned(), |t| format!("Asked you: {}", crate::fork::astrolabe_question::short(t)));
        // What was typed and never went can still go, as a message.
        let unsent = (decision != "allow").then(|| crate::fork::astrolabe_question::unsent(id)).flatten();
        div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(px(8.))
            .gap_y(px(2.))
            .text_size(tokens::text::META)
            .text_color(dim)
            .child(div().min_w(px(0.)).child(SharedString::from(asked)))
            .child(div().min_w(px(0.)).when(answer, |d| d.text_color(ink)).child(SharedString::from(end)))
            .when_some(unsent, |el, words| {
                let id = ElementId::Name(format!("as-unsent-{id}").into());
                el.child(super::message_actions::action_button(id, "Put your answer in the message box").on_click(cx.listener(move |this, _, window, cx| this.add_to_draft(&words, window, cx))))
            })
            .into_any_element()
    }

    pub(super) fn render_approval_block(&self, block_index: usize, cx: &Context<Self>) -> AnyElement {
        let Some(block) = self.store.blocks.get(block_index) else {
            return div().into_any_element();
        };
        let BlockKind::Approval { id, title, kind, resolved, refused, .. } = &block.kind else {
            return div().into_any_element();
        };
        // An answer the relay refused is on the card, which still waits.
        if kind.as_deref() == Some(QUESTION) {
            return self.render_question(id, title.as_deref(), resolved.as_deref(), cx);
        }
        if resolved.is_none() && refused.is_none() {
            // Single approval path: embed `astrolabe_card::render_card(id)` directly.
            return crate::fork::astrolabe_card::render_card(id);
        }
        let dim = crate::settings::color("dim");
        let blocked = crate::settings::color("blocked");
        let (msg, color) = if let Some(r) = refused {
            (format!("Approval refused: {r}"), blocked)
        } else if resolved.as_deref() == Some("none") {
            ("The agent stopped waiting for this approval".to_owned(), dim)
        } else {
            (format!("Approval resolved: {}", resolved.as_deref().unwrap_or("done")), dim)
        };
        div().w_full().text_size(tokens::text::META).text_color(color).child(SharedString::from(msg)).into_any_element()
    }

    /// A quiet line under a finished turn: "Done in 1m 12s", or the failure in red.
    pub(super) fn render_turn_end(&self, block_index: usize) -> AnyElement {
        let Some(BlockKind::TurnEnd { duration_ms, is_error }) = self.store.blocks.get(block_index).map(|b| &b.kind) else {
            return div().into_any_element();
        };
        let color = crate::settings::color(if *is_error { "blocked" } else { "dim" });
        div()
            .w_full()
            .h(px(20.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .when(*is_error, |d| d.child(step_mark(StepState::Failed)))
            .child(div().text_size(tokens::text::META).text_color(color).child(SharedString::from(turn_end_text(*duration_ms, *is_error))))
            .into_any_element()
    }
}

/// How a question ended, and whether that is the person's own answer. `decision` is the relay's; what
/// was answered is known only where it was answered.
fn question_end(decision: &str, said: Option<Said>) -> (String, bool) {
    match (decision, said) {
        ("allow", Some(Said::Answered(words))) => (crate::fork::astrolabe_question::short(&words), true),
        ("allow", _) => ("You answered".to_owned(), false),
        ("deny", Some(Said::Skipped)) => ("You skipped it".to_owned(), false),
        // Skipped in another window, or its time ran out: the relay says the same for both.
        ("deny", _) => ("No answer was given".to_owned(), false),
        _ => ("The agent went on without an answer".to_owned(), false),
    }
}

/// "Done in 1m 12s"; "Stopped with an error after 4s"; no time when the relay sent none.
fn turn_end_text(duration_ms: Option<u64>, is_error: bool) -> String {
    let lead = if is_error { "Stopped with an error" } else { "Done" };
    match duration_ms {
        Some(ms) => {
            let secs = (ms + 500) / 1000;
            let took = match (secs / 60, secs % 60) {
                (0, 0) => "under a second".to_owned(),
                (0, s) => format!("{s}s"),
                (m, 0) => format!("{m}m"),
                (m, s) => format!("{m}m {s}s"),
            };
            let joiner = if is_error { "after" } else { "in" };
            format!("{lead} {joiner} {took}")
        }
        None => lead.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_says_how_it_ended() {
        assert_eq!(question_end("allow", Some(Said::Answered("After 3 tries".into()))), ("After 3 tries".to_owned(), true));
        assert_eq!(question_end("allow", None).0, "You answered");
        assert_eq!(question_end("deny", Some(Said::Skipped)).0, "You skipped it");
        assert_eq!(question_end("deny", None).0, "No answer was given");
        assert_eq!(question_end("none", None).0, "The agent went on without an answer");
    }

    #[test]
    fn turn_end_reads_in_words() {
        assert_eq!(turn_end_text(Some(72_000), false), "Done in 1m 12s");
        assert_eq!(turn_end_text(Some(120_000), false), "Done in 2m");
        assert_eq!(turn_end_text(Some(4_200), true), "Stopped with an error after 4s");
        assert_eq!(turn_end_text(Some(200), false), "Done in under a second");
        assert_eq!(turn_end_text(None, false), "Done");
    }
}
