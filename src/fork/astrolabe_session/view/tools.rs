//! FORK(astrolabe-session): Tool call rows and their diff and output previews.

use super::*;
use super::rows::{StepState, step_body, step_mark, step_row, tool_title};

impl SessionView {
    pub(super) fn render_tool_call_block(&self, ix: usize, row_key: &str, block_index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(block) = self.store.blocks.get(block_index) else {
            return div().into_any_element();
        };
        let BlockKind::ToolCall(node) = &block.kind else {
            return div().into_any_element();
        };
        self.render_tool_node(ix, row_key, node, cx)
    }

    pub(super) fn render_tool_node(&self, ix: usize, row_key: &str, node: &ToolCallNode, cx: &mut Context<Self>) -> AnyElement {
        let fg = crate::settings::color("foreground");
        let dim = crate::settings::color("dim");
        let border = crate::settings::color("border");
        let done = crate::settings::color("done");

        let default_open = node.is_error || node.approval_id.is_some() || node.diff.is_some();
        let has_active_nested = node.has_active_nested();
        let open = self.store.is_row_open(row_key, default_open, has_active_nested);
        let key_owned = row_key.to_owned();

        let state = StepState::of_tool(node);
        let (known, title) = tool_title(&node.name, &node.target_summary().unwrap_or_default());

        let mut card = div().w_full().flex().flex_col().child(
            step_row(ElementId::Name(format!("as-tool-{row_key}").into()), open, known, title.into(), state)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_step(ix, &key_owned, default_open, has_active_nested);
                    cx.notify();
                }))
                .when_some(node.diff.as_ref(), |d, diff| {
                    if self.look.is_some() {
                        // Whole, however long the name: the name gives way.
                        let counts = format!("{} added, {} removed", diff.added, diff.removed);
                        return d.child(div().flex_none().text_size(tokens::text::BODY).text_color(dim).child(SharedString::from(counts)));
                    }
                    d.child(
                        div()
                            .flex_none()
                            .text_size(tokens::text::META)
                            .text_color(done)
                            .child(SharedString::from(format!("+{} −{}", diff.added, diff.removed))),
                    )
                })
                .when_some(node.duration_ms.filter(|ms| *ms >= 1000), |d, ms| {
                    d.child(div().flex_none().text_size(tokens::text::META).text_color(dim).child(SharedString::from(format!("{}s", ms / 1000))))
                })
                .child(step_mark(state)),
        );
        let mut body = step_body();
        let mut has_body = false;

        // Single approval path: embed `astrolabe_card::render_card(id)` directly.
        // NEVER draw a second Allow button here!
        if let Some(approval_id) = &node.approval_id {
            if node.approval_status.is_none() {
                body = body.child(crate::fork::astrolabe_card::render_card(approval_id));
                has_body = true;
            } else if let Some(status) = &node.approval_status {
                let line = if status == "none" { "The agent stopped waiting for this approval".to_owned() } else { format!("Approval: {}", vis(status)) };
                body = body.child(
                    div()
                        .text_size(tokens::text::META)
                        .text_color(dim)
                        .child(SharedString::from(line)),
                );
                has_body = true;
            }
        }

        if open {
            if let Some(diff) = &node.diff {
                body = body.child(render_diff_preview(diff, true));
                has_body = true;
            }
            if !node.progress.is_empty() && !node.complete {
                body = body.child(render_output_box(&node.progress, false));
                has_body = true;
            }
            if !node.output.is_empty() {
                body = body.child(render_output_box(&node.output, node.is_error));
                has_body = true;
            }
            if !node.child_blocks.is_empty() {
                let mut sub = div()
                    .w_full()
                    .pl(px(10.))
                    .border_l_2()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(tokens::text::META).font_weight(FontWeight::SEMIBOLD).text_color(dim).child("Subagent"));
                for child in &node.child_blocks {
                    match &child.kind {
                        BlockKind::AssistantText { text, .. } if !text.trim().is_empty() => {
                            sub = sub.child(div().text_size(tokens::text::META).text_color(fg).child(SharedString::from(strip_invisible(text))));
                        }
                        BlockKind::ToolCall(ct) => {
                            let ctarget = ct.target_summary().unwrap_or_default();
                            sub = sub.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(6.))
                                    .text_size(tokens::text::META)
                                    .text_color(dim)
                                    .child(SharedString::from(vis(&ct.name)))
                                    .child(SharedString::from(vis(&ctarget))),
                            );
                        }
                        _ => {}
                    }
                }
                body = body.child(sub);
                has_body = true;
            }
        }
        if has_body {
            card = card.child(self.step_body_for(row_key, body));
        }

        card.into_any_element()
    }

}

/// A line of code with each hidden character as an escape, so it can't read as another line.
fn plain_code(text: &str) -> String {
    let escaped = |c: char| c != '\t' && crate::fork::astrolabe_card::hidden(c);
    if !text.contains(escaped) {
        return text.to_owned();
    }
    text.chars().map(|c| if escaped(c) { c.escape_unicode().to_string() } else { c.to_string() }).collect()
}

/// The box code and output sit in: under the look, the chrome's ground and the terminal's font.
fn code_box() -> gpui::Div {
    let el = div().w_full().rounded(tokens::radius::CONTROL);
    if crate::fork::look::on() {
        el.px(px(12.)).py(px(8.)).bg(crate::settings::color("chrome")).font_family(SharedString::from(crate::settings::terminal_font()))
    } else {
        el.p(px(6.)).bg(crate::settings::color("background"))
    }
}

/// Cap full-diff preview lines in the Files tab so large `Write` tool diffs do not
/// build thousands of unvirtualized GPUI `div()` elements in a single frame.
const MAX_FULL_DIFF_LINES: usize = 400;

pub(super) fn render_diff_preview(diff: &DiffSummary, inline_cap: bool) -> gpui::Div {
    let fg = crate::settings::color("foreground");
    let dim = crate::settings::color("dim");
    let done = crate::settings::color("done");
    let blocked = crate::settings::color("blocked");

    let (lines, full_truncated) = if inline_cap {
        (diff.inline_lines(), 0)
    } else if diff.lines.len() > MAX_FULL_DIFF_LINES {
        (&diff.lines[..MAX_FULL_DIFF_LINES], diff.lines.len() - MAX_FULL_DIFF_LINES)
    } else {
        (diff.lines.as_slice(), 0)
    };
    let mut box_el = code_box()
        .flex()
        .flex_col()
        .gap(px(1.))
        .text_size(tokens::text::META);

    for line in lines {
        let (prefix, color) = match line.kind {
            DiffLineKind::Added => ("+ ", done),
            DiffLineKind::Removed => ("- ", blocked),
            DiffLineKind::Context => ("  ", fg),
        };
        box_el = box_el.child(div().text_color(color).child(SharedString::from(format!("{prefix}{}", plain_code(&line.text)))));
    }
    if inline_cap && diff.truncated_inline > 0 {
        box_el = box_el.child(
            div()
                .pt(px(2.))
                .text_color(dim)
                .child(SharedString::from(format!("… +{} more lines (see Files tab)", diff.truncated_inline))),
        );
    } else if full_truncated > 0 {
        box_el = box_el.child(
            div()
                .pt(px(2.))
                .text_color(dim)
                .child(SharedString::from(format!("… +{full_truncated} more lines (truncated for display)"))),
        );
    }
    box_el
}

pub(super) fn render_output_box(text: &str, is_error: bool) -> gpui::Div {
    let dim = crate::settings::color("dim");
    let blocked = crate::settings::color("blocked");
    // Cap inline preview length so 50KB bash output never creates a giant layout box.
    let text = strip_invisible(text);
    let preview: String = if text.len() > 4096 {
        let mut s: String = text.chars().take(2048).collect();
        s.push_str("\n… (truncated)");
        s
    } else {
        text
    };
    code_box()
        .text_size(tokens::text::META)
        .text_color(if is_error { blocked } else { dim })
        .child(SharedString::from(preview))
}
