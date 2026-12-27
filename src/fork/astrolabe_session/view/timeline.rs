//! FORK(astrolabe-session): Chat timeline rows: user and agent text, thinking, activity groups, approvals, notices.

use super::*;
use super::super::markdown::MarkdownChunk;
use super::rows::{StepState, activity_summary, step_body, step_detail, step_mark, step_row, tool_title};

impl SessionView {
    // --- Chat timeline row renderer ---

    pub(super) fn render_timeline_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.store.timeline_row(ix).cloned() else {
            return div().into_any_element();
        };

        // The person's own message appears at once; what the agent adds arrives.
        let arrives = !matches!(row, TimelineRow::User { .. }) && self.motion.is_fresh(row.row_key());
        if let Some(look) = self.look {
            return self.render_on_track(ix, look, row, arrives, cx);
        }
        let arrive_id = ElementId::Name(format!("as-arrive-{}", row.row_key()).into());
        let inner = self.render_row_content(ix, row, cx);
        let row = div().w_full().px(px(12.)).py(px(4.)).child(inner);
        if arrives {
            tokens::arrive(row.relative(), arrive_id).into_any_element()
        } else {
            row.into_any_element()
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
            TimelineRow::Approval { block_index, .. } => self.render_approval_block(block_index),
            TimelineRow::SystemNotice { block_index, .. } => self.render_system_notice(block_index),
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
        let fg = crate::settings::color("foreground");
        let hover = crate::settings::color("hover");

        // Your messages are bubbles on the right; the agent's text runs full width on the left.
        let block_id = block.id;
        let bubble = div()
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(2.))
            .child(
                div()
                    .max_w(gpui::relative(0.78))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded_tl(px(12.))
                    .rounded_tr(px(12.))
                    .rounded_bl(px(12.))
                    .rounded_br(px(4.))
                    .bg(hover)
                    .text_size(tokens::text::BODY)
                    .text_color(fg)
                    .child(self.find_in_text(block_id, text, cx)),
            );
        let copy = (!*optimistic).then_some(block_index);
        let pending = optimistic.then_some("Sending…");
        self.with_message_actions(block_id, copy, pending, true, bubble, cx)
    }

    pub(super) fn render_assistant_text(&mut self, block_index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(block) = self.store.blocks.get(block_index) else {
            return div().into_any_element();
        };
        let block_id = block.id;
        let BlockKind::AssistantText { chunks, text, complete, .. } = &block.kind else {
            return div().into_any_element();
        };
        let has_copy = *complete && !text.trim().is_empty();
        // FORK(text-look): the look picked in the Doc pane's Aa menu, when chat follows it.
        let style = self.text_look.as_ref().map_or_else(|| TextViewStyle::from_theme(&Theme::global(cx)), |look| look.style(cx));

        let mut container = div().w_full().flex().flex_col().gap(px(4.));
        if let Some(look) = &self.text_look {
            container = look.frame(container).gap(TextLook::block_gap(&style, px(4.)));
        }
        // A finished message's last paragraph is as settled as the others, so it is kept like them.
        let last = find::last_piece(block_id, chunks, *complete).map(|((_, index, hash), text)| MarkdownChunk { index, hash, text: text.to_owned() });
        let writing = if last.is_some() { String::new() } else { strip_invisible(&chunks.streaming) };
        for chunk in chunks.completed.clone().iter().chain(&last) {
            let state = cached_markdown_entity(
                &mut self.markdown_cache,
                &mut self.markdown_cache_order,
                block_id,
                chunk.index,
                chunk.hash,
                &chunk.text,
                cx,
            );
            let view = TextView::new(&state)
                .style(style.clone())
                .shared_code_block_highlighter(CODE_BLOCK_HIGHLIGHTER.clone())
                .scrollable(false)
                .selectable(true)
                .markdown_raw_html(false)
                .on_link_click(open_link);
            container = container.child(self.find_in_markdown((block_id, chunk.index, chunk.hash), &state, view, cx));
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
        self.with_message_actions(block_id, copy, None, false, container, cx)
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
                step_row(ElementId::Name(format!("as-think-{row_key}").into()), open, "…", label.into(), state)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_step(ix, &key_owned, false, false);
                        cx.notify();
                    }))
                    .child(step_mark(state)),
            )
            .when(open && !text.is_empty(), |d| {
                d.child(self.step_body_for(row_key, step_body().text_size(tokens::text::META).text_color(dim).child(SharedString::from(text.clone()))))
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
            step_row(ElementId::Name(format!("as-grp-{row_key}").into()), open, "≡", label.into(), state)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_step(ix, &key_owned, false, false);
                    cx.notify();
                }))
                .when(self.look.is_some(), |d| {
                    d.child(step_detail(track::named(&nodes)))
                })
                .child(step_mark(state)),
        );

        if open {
            let mut body = step_body();
            if let Some(tidx) = preceding_thinking {
                if let Some(BlockKind::Thinking { text, .. }) = self.store.blocks.get(tidx).map(|b| &b.kind) {
                    if !text.is_empty() {
                        body = body.child(div().text_size(tokens::text::META).text_color(dim).child(SharedString::from(text.clone())));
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


    pub(super) fn render_approval_block(&self, block_index: usize) -> AnyElement {
        let Some(block) = self.store.blocks.get(block_index) else {
            return div().into_any_element();
        };
        let BlockKind::Approval { id, resolved, refused, .. } = &block.kind else {
            return div().into_any_element();
        };
        if resolved.is_none() && refused.is_none() {
            // Single approval path: embed `astrolabe_card::render_card(id)` directly.
            return crate::fork::astrolabe_card::render_card(id);
        }
        let dim = crate::settings::color("dim");
        let blocked = crate::settings::color("blocked");
        let (msg, color) = if let Some(r) = refused {
            (format!("Approval refused: {r}"), blocked)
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
            .when(self.look.is_none(), |d| d.px(px(8.)))
            .h(px(20.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(step_mark(if *is_error { StepState::Failed } else { StepState::Done }))
            .child(div().text_size(tokens::text::META).text_color(color).child(SharedString::from(turn_end_text(*duration_ms, *is_error))))
            .into_any_element()
    }

    pub(super) fn render_system_notice(&self, block_index: usize) -> AnyElement {
        let Some(block) = self.store.blocks.get(block_index) else {
            return div().into_any_element();
        };
        let BlockKind::SystemNotice { subtype, message, detail } = &block.kind else {
            return div().into_any_element();
        };
        let dim = crate::settings::color("dim");
        let blocked = crate::settings::color("blocked");
        let border = crate::settings::color("border");
        let is_err = subtype.contains("error") || subtype.contains("rate_limit");
        let text = if let Some(d) = detail {
            format!("[{subtype}] {message} — {d}")
        } else if !subtype.is_empty() {
            format!("[{subtype}] {message}")
        } else {
            message.clone()
        };
        div()
            .w_full()
            .px(px(8.))
            .py(px(4.))
            .rounded(tokens::radius::CONTROL)
            .border_1()
            .border_color(if is_err { blocked } else { border })
            .text_size(tokens::text::META)
            .text_color(if is_err { blocked } else { dim })
            .child(SharedString::from(text))
            .into_any_element()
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
    fn turn_end_reads_in_words() {
        assert_eq!(turn_end_text(Some(72_000), false), "Done in 1m 12s");
        assert_eq!(turn_end_text(Some(120_000), false), "Done in 2m");
        assert_eq!(turn_end_text(Some(4_200), true), "Stopped with an error after 4s");
        assert_eq!(turn_end_text(Some(200), false), "Done in under a second");
        assert_eq!(turn_end_text(None, false), "Done");
    }
}
