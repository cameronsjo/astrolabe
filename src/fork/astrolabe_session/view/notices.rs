//! FORK(astrolabe-session): Lines the agent's own machinery adds to a chat: hooks that ran, and notices.

use super::super::notices::{HookNote, hooks_line, notice_words};
use super::rows::{StepState, step_body, step_mark, step_row};
use super::tools::render_output_box;
use super::*;

/// How tall what a hook said may be before it scrolls.
const NOTE_HEIGHT: f32 = 320.;

impl SessionView {
    /// Hooks that ran together: one line, which opens to what each one said.
    pub(super) fn render_hooks(&mut self, ix: usize, row_key: &str, blocks: Range<usize>, cx: &mut Context<Self>) -> AnyElement {
        let ran = self.store.blocks.get(blocks).unwrap_or_default().iter().filter_map(|b| match &b.kind {
            BlockKind::Hook(hook) => Some((b.id, hook)),
            _ => None,
        });
        let ran: Vec<(u64, &HookNote)> = ran.collect();
        let (line, failed) = hooks_line(&ran.iter().map(|(_, hook)| *hook).collect::<Vec<_>>());
        let open = self.store.is_row_open(row_key, false, false);
        let head = self
            .fold_row(ix, row_key, open, vis(&line), StepState::Quiet, cx)
            .when(failed > 0, |d| {
                d.child(div().flex_none().text_size(tokens::text::META).text_color(crate::settings::color("blocked")).child(format!("{failed} failed")))
            });
        let column = div().w_full().flex().flex_col().child(head);
        if !open {
            return column.into_any_element();
        }

        let hooks: Vec<(u64, HookNote)> = ran.into_iter().map(|(id, hook)| (id, hook.clone())).collect();
        let mut body = step_body().gap(px(0.));
        let mut quiet = 0;
        let all = hooks.len();
        for (id, hook) in hooks {
            if hook.text.is_empty() && !hook.failed {
                quiet += 1;
                continue;
            }
            body = body.child(self.render_hook(ix, id, &hook, cx));
        }
        if quiet > 0 {
            let more = if quiet < all { " more" } else { "" };
            let words = format!("{quiet}{more} ran and said nothing");
            body = body.child(div().py(px(4.)).text_size(tokens::text::META).text_color(crate::settings::color("dim")).child(words));
        }
        let body = div().w_full().pl(px(14.)).border_l_1().border_color(crate::settings::color("border")).child(body);
        column.child(self.step_body_for(row_key, div().w_full().child(body))).into_any_element()
    }

    /// One hook: its name, or how it failed, which opens to its words.
    fn render_hook(&mut self, ix: usize, id: u64, hook: &HookNote, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("hook:{id}");
        let (label, state) = match (hook.failed, hook.exit_code) {
            (true, Some(code)) => (format!("A hook failed (exit {code})"), StepState::Failed),
            (true, None) => ("A hook failed".to_owned(), StepState::Failed),
            _ => (hook.title.clone(), StepState::Quiet),
        };
        let open = self.store.is_row_open(&key, false, false);
        let column = div().w_full().flex().flex_col().child(self.fold_row(ix, &key, open, label, state, cx).child(step_mark(state)));
        if !open {
            return column.into_any_element();
        }
        let words = if hook.failed {
            render_output_box(if hook.text.is_empty() { "It said nothing." } else { &hook.text }, true).into_any_element()
        } else {
            self.render_note(id, &hook.text, cx)
        };
        column.child(self.step_body_for(&key, step_body().child(words))).into_any_element()
    }

    /// Markdown in a box of its own, which scrolls when it is long.
    fn render_note(&mut self, id: u64, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let state = cached_markdown_entity(&mut self.markdown_cache, &mut self.markdown_cache_order, (id, 0, 0), text, cx);
        let style = self.text_look.as_ref().map_or_else(|| TextViewStyle::from_theme(&Theme::global(cx)), |look| look.style(cx));
        // A title in a note is no louder than its words, only heavier.
        let style = style.with_heading(|_| gpui::StyleRefinement::default().text_size(tokens::text::BODY).font_weight(FontWeight::SEMIBOLD));
        div()
            .id(ElementId::Name(format!("as-note-{id}").into()))
            .w_full()
            .max_h(px(NOTE_HEIGHT))
            .overflow_y_scroll()
            .px(px(14.))
            .py(px(10.))
            .rounded(tokens::radius::CARD)
            .bg(crate::settings::color("raised"))
            .border_1()
            .border_color(crate::settings::color("border"))
            .text_size(tokens::text::BODY)
            .child(
                TextView::new(&state)
                    .style(style)
                    .shared_code_block_highlighter(CODE_BLOCK_HIGHLIGHTER.clone())
                    .scrollable(false)
                    .selectable(true)
                    .markdown_raw_html(false)
                    .on_link_click(open_link),
            )
            .into_any_element()
    }

    /// A notice as a quiet line of words. An error is boxed in red; anything longer opens under its line.
    pub(super) fn render_system_notice(&self, ix: usize, row_key: &str, block_index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(BlockKind::SystemNotice { subtype, message, detail }) = self.store.blocks.get(block_index).map(|b| &b.kind) else {
            return div().into_any_element();
        };
        let (words, detail) = notice_words(subtype, message, detail.as_deref());
        let words = vis(&words);
        if subtype.contains("error") || subtype.contains("rate_limit") {
            let blocked = crate::settings::color("blocked");
            return div()
                .w_full()
                .px(px(8.))
                .py(px(4.))
                .rounded(tokens::radius::CONTROL)
                .border_1()
                .border_color(blocked)
                .text_size(tokens::text::META)
                .text_color(blocked)
                .child(words)
                .when_some(detail, |d, more| d.child(div().child(vis(&more))))
                .into_any_element();
        }
        let Some(detail) = detail else {
            let line = div().w_full().py(px(4.)).text_size(tokens::text::META).text_color(crate::settings::color("dim"));
            return line.when(self.look.is_none(), |d| d.px(px(8.))).child(words).into_any_element();
        };
        let open = self.store.is_row_open(row_key, false, false);
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(self.fold_row(ix, row_key, open, words, StepState::Quiet, cx))
            .when(open, |d| d.child(self.step_body_for(row_key, step_body().child(render_output_box(&detail, false)))))
            .into_any_element()
    }

    /// A step's line that opens and closes `row_key`, in the list's row `ix`.
    fn fold_row(&self, ix: usize, row_key: &str, open: bool, label: String, state: StepState, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let key = row_key.to_owned();
        step_row(ElementId::Name(format!("as-fold-{row_key}").into()), open, "·", label.into(), state).on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_step(ix, &key, false, false);
            cx.notify();
        }))
    }
}
