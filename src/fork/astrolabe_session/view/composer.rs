//! FORK(astrolabe-session): Docked composer: notices, queue, popups, draft, and controls.

use crate::fork::look::{icon, Icon};
use super::menus::{ChipMenu, effort_chip_label, mode_chip_label};
use super::*;

impl SessionView {
    // --- Docked composer ---

    pub(super) fn render_composer(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let fg = crate::settings::color("foreground");
        let dim = crate::settings::color("dim");
        let surface = crate::settings::color("surface");
        let raised = crate::settings::color("raised");
        let border = crate::settings::color("border");
        let accent = crate::settings::color("accent");
        let blocked = crate::settings::color("blocked");
        let hover = crate::settings::color("hover");

        // The composer is one rounded box (add a file, draft, chips, send) with notices, the queue, and
        // popups stacked above it, all on the pane's own background.
        let mut box_el = div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(12.))
            .pt(px(4.))
            .pb(px(12.));

        // Connection / error banner when not Live. An empty Chat tab says it in the
        // middle of the pane instead (`quiet.rs`); Plan and Files keep the banner.
        let empty = self.store.timeline_len() == 0 && self.store.active_tab == SessionTab::Chat;
        match &self.store.connection {
            _ if empty => {}
            ConnectionState::Reconnecting { attempt, error } => {
                let msg = error.as_deref().unwrap_or("reconnecting to astrolabe-relay");
                box_el = box_el.child(
                    div()
                        .text_size(tokens::text::META)
                        .text_color(dim)
                        .child(SharedString::from(format!("Reconnecting (attempt {attempt}): {msg}"))),
                );
            }
            ConnectionState::Error(e) => {
                // Escaped, with the next step (a version mismatch's) on its own line.
                box_el = box_el.child(crate::fork::astrolabe_card::error_lines(e));
            }
            _ => {}
        }
        if let Some(err) = &self.store.last_error {
            box_el = box_el.child(crate::fork::astrolabe_card::error_lines(err));
        }

        // One status line while the agent runs: what it is doing, and Stop.
        if self.store.is_busy() {
            let waiting = self.store.waiting_on_approval();
            let stopping = self.store.stopping().map(|s| s.since.elapsed().as_secs());
            let working = crate::settings::color("working");
            box_el = box_el.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(6.))
                    .h(px(24.))
                    .child(tokens::spinner(px(12.), working))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(tokens::text::META)
                            .text_color(working)
                            .child(SharedString::from(match stopping {
                                Some(secs) => status_text("Stopping".into(), Some(secs)),
                                None => status_text(
                                    if waiting { "Waiting on you".into() } else { self.current_step() },
                                    self.busy_since.map(|t| t.elapsed().as_secs()),
                                ),
                            })),
                    )
                    // A Stop that takes a while can be pressed again.
                    .when(self.offers_stop(), |el| el.child(
                        div()
                            .id("as-stop-btn")
                            .flex_none()
                            .px(px(8.))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .rounded(tokens::radius::CONTROL)
                            .border_1()
                            .border_color(border)
                            .cursor_pointer()
                            .text_size(tokens::text::META)
                            .text_color(dim)
                            .hover(|h| h.bg(hover).text_color(blocked))
                            .active(|s| s.bg(tokens::press()))
                            .on_click(cx.listener(|this, _, window, cx| this.send_stop(window, cx)))
                            .child(if stopping.is_some() { "Stop now" } else { "Stop" }),
                    )),
            );
        }

        // Queued / steering messages: one quiet row each, removed with its close button.
        if !self.store.queued_messages.is_empty() {
            let mut tray = div().w_full().flex().flex_col().gap(px(4.));
            for q in &self.store.queued_messages {
                let cid = q.client_id.clone();
                tray = tray.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(tokens::radius::CONTROL)
                        .bg(hover)
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(tokens::text::META)
                                .text_color(dim)
                                .child(SharedString::from(format!("{} {}", queued_lead(&q.behavior), vis(&q.text)))),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(format!("as-withdraw-{}", q.client_id).into()))
                                .group("as-withdraw")
                                .aria_label("Take back this message")
                                .flex_none()
                                .p(px(4.))
                                .rounded(tokens::radius::CONTROL)
                                .cursor_pointer()
                                .active(|s| s.opacity(tokens::state::PRESS))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.withdraw_message(&cid, cx);
                                }))
                                .child(icon(Icon::Close, px(12.), dim).id("mark").group_hover("as-withdraw", move |s| s.text_color(blocked))),
                        ),
                );
            }
            box_el = box_el.child(tray);
        }

        // Slash command popup when draft starts with `/`.
        if let Some(prefix) = self.store.composer_draft.strip_prefix('/') {
            let needle = prefix.split_whitespace().next().unwrap_or("").to_lowercase();
            let matches: Vec<_> = self
                .store
                .capabilities
                .slash_commands
                .iter()
                .filter(|c| c.name.to_lowercase().starts_with(&needle))
                .take(6)
                .collect();
            if !matches.is_empty() {
                let mut popup = div()
                    .w_full()
                    .p(px(6.))
                    .rounded(tokens::radius::CONTROL)
                    .bg(raised)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap(px(2.));
                for cmd in matches {
                    let insert = format!("/{} ", cmd.name);
                    let desc = cmd.description.clone().unwrap_or_default();
                    popup = popup.child(
                        div()
                            .id(ElementId::Name(format!("as-slash-{}", cmd.name).into()))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(tokens::radius::CONTROL)
                            .cursor_pointer()
                            .hover(|h| h.bg(surface))
                            .active(|s| s.bg(tokens::press()))
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.composer.update(cx, |input, cx| {
                                    input.set_value(&insert, window, cx);
                                });
                                this.store.composer_draft = insert.clone();
                                cx.notify();
                            }))
                            .child(div().text_size(tokens::text::META).font_weight(FontWeight::MEDIUM).text_color(fg).child(SharedString::from(format!("/{}", cmd.name))))
                            .child(div().flex_1().truncate().text_size(tokens::text::META).text_color(dim).child(SharedString::from(desc))),
                    );
                }
                box_el = box_el.child(popup);
            }
        }

        // `@` file mention popup when draft ends with `@<query>`.
        if let (Some(mention), Some(cwd)) = (
            active_mention_token(&self.store.composer_draft),
            self.store.plan.cwd.clone(),
        ) {
            self.ensure_mention_scan(PathBuf::from(&cwd), cx);
            let matches = self.cached_mention_matches(Path::new(&cwd), &mention.query);
            if !matches.is_empty() {
                let mut popup = div()
                    .w_full()
                    .p(px(6.))
                    .rounded(tokens::radius::CONTROL)
                    .bg(raised)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap(px(2.));
                for (i, path) in matches.into_iter().enumerate() {
                    let chosen = path.clone();
                    popup = popup.child(
                        div()
                            .id(ElementId::Name(format!("as-mention-{i}").into()))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(tokens::radius::CONTROL)
                            .cursor_pointer()
                            .hover(|h| h.bg(surface))
                            .active(|s| s.bg(tokens::press()))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let updated = replace_active_mention(&this.store.composer_draft, &chosen);
                                this.composer.update(cx, |input, cx| {
                                    input.set_value(&updated, window, cx);
                                });
                                this.store.composer_draft = updated;
                                cx.notify();
                            }))
                            .child(div().text_size(tokens::text::META).font_weight(FontWeight::MEDIUM).text_color(accent).child("@"))
                            .child(div().flex_1().truncate().text_size(tokens::text::META).text_color(fg).child(SharedString::from(path))),
                    );
                }
                box_el = box_el.child(popup);
            }
        }

        // Staged paste/file attachment strip above the composer.
        if !self.attachments.is_empty() {
            let mut strip = div().w_full().flex().flex_row().flex_wrap().gap(px(4.));
            for att in &self.attachments {
                let att_id = att.id;
                let kind_badge = if att.is_image { "IMG" } else { "FILE" };
                let caption = att.chip_caption();
                strip = strip.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.))
                        .px(px(7.))
                        .py(px(3.))
                        .rounded(tokens::radius::CONTROL)
                        .bg(raised)
                        .border_1()
                        .border_color(border)
                        .child(
                            div()
                                .text_size(tokens::text::META)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(accent)
                                .child(kind_badge),
                        )
                        .child(
                            div()
                                .max_w(px(220.))
                                .truncate()
                                .text_size(tokens::text::META)
                                .text_color(fg)
                                .child(SharedString::from(caption)),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(format!("as-att-rm-{att_id}").into()))
                                .group("as-att-rm")
                                .aria_label("Remove this file")
                                .cursor_pointer()
                                .p(px(2.))
                                .active(|s| s.opacity(tokens::state::PRESS))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if remove_attachment(&mut this.attachments, att_id) {
                                        cx.notify();
                                    }
                                }))
                                .child(icon(Icon::Close, px(12.), dim).id("mark").group_hover("as-att-rm", move |s| s.text_color(blocked))),
                        ),
                );
            }
            box_el = box_el.child(strip);
        }

        // Prompt suggestion chips.
        if !self.store.prompt_suggestions.is_empty() {
            let mut chips = div().w_full().flex().flex_row().flex_wrap().gap(px(4.));
            for (i, suggestion) in self.store.prompt_suggestions.iter().take(4).enumerate() {
                let s = suggestion.clone();
                chips = chips.child(
                    div()
                        .id(ElementId::Name(format!("as-suggest-{i}").into()))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(tokens::radius::PILL)
                        .bg(raised)
                        .border_1()
                        .border_color(border)
                        .cursor_pointer()
                        .text_size(tokens::text::META)
                        .text_color(fg)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.composer.update(cx, |input, cx| {
                                input.set_value(&s, window, cx);
                            });
                            this.submit_composer(None, window, cx);
                        }))
                        .child(SharedString::from(vis(suggestion))),
                );
            }
            box_el = box_el.child(chips);
        }

        // One box: the draft, then a row of plain-word chips and a round send button.
        let model_label = self.model_label();
        let effort_label = effort_chip_label(self.store.plan.effort.as_deref());
        let actual_perm = self.store.plan.permission_mode.as_deref().unwrap_or("manual");
        let perm_label = match self.pending_permission_mode.as_deref() {
            Some(p) if p != actual_perm => format!("{}, switching to {}…", mode_chip_label(actual_perm), mode_chip_label(p)),
            _ => mode_chip_label(actual_perm),
        };
        // While the agent is being ended, a message starts the next one: it steers nothing.
        let busy = self.steers();

        let look = self.look.is_some();
        let chip = |id: &'static str, text: String| {
            div()
                .id(id)
                .min_w(px(0.))
                .max_w(px(180.))
                .px(px(8.))
                .h(px(28.))
                .flex()
                .items_center()
                .rounded(tokens::radius::CONTROL)
                .cursor_pointer()
                .text_size(tokens::text::META)
                .text_color(dim)
                .hover(|h| h.bg(hover).text_color(fg))
                .active(|s| s.bg(tokens::press()))
                .child(div().min_w(px(0.)).truncate().child(SharedString::from(text)))
        };

        let round_btn = |id: &'static str| {
            div()
                .id(id)
                .flex_none()
                .size(px(34.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .text_size(tokens::text::TITLE)
        };

        let numbers = super::header::header_metrics(self.store.plan.context_pct, self.store.plan.cost_usd);
        let (send, send_ink) = if look { ("solid", "solid_foreground") } else { ("accent", "background") };
        let (send, send_ink) = (crate::settings::color(send), crate::settings::color(send_ink));
        let controls = div()
            // On a line of its own it still ends at the right edge.
            .ml_auto()
            .max_w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .child(self.with_menu(ChipMenu::Model, chip("as-pill-model", model_label), cx))
            .child(self.with_menu(ChipMenu::Effort, chip("as-pill-effort", effort_label), cx))
            .child(self.with_menu(ChipMenu::Mode, chip("as-pill-perm", perm_label), cx))
            .when(!numbers.is_empty(), |d| {
                d.child(div().min_w(px(0.)).truncate().px(px(8.)).text_size(tokens::text::META).text_color(dim).child(SharedString::from(numbers)))
            })
            .child(
                // Mid-turn, a send steers the agent, so the button says so in a word.
                round_btn("as-send-btn")
                    .when(busy, |d| d.w_auto().px(px(14.)).text_size(tokens::text::BODY))
                    .bg(send)
                    .text_color(send_ink)
                    .on_click(cx.listener(|this, _, window, cx| this.submit_composer(None, window, cx)))
                    .aria_label(if busy { "Steer" } else { "Send" })
                    .map(|d| if busy { d.child("Steer") } else { d.child(icon(Icon::ArrowUp, px(18.), send_ink)) }),
            );

        box_el.child(
            div()
                .w_full()
                .flex()
                .rounded(crate::fork::look::BOX)
                .bg(raised)
                .border_1()
                .border_color(border)
                // The draft, its words and Send side by side, wrapping when narrow.
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .p(px(6.))
                // Up and Down in an empty draft walk back through what you sent. Captured
                // before the textarea sees them; any other draft keeps normal cursor keys.
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    let older = match ev.keystroke.key.as_str() {
                        "up" => true,
                        "down" => false,
                        _ => return,
                    };
                    if ev.keystroke.modifiers.modified() {
                        return;
                    }
                    if this.recall(older, window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" && this.open_menu.is_some() {
                        // Esc closes an open chip menu before it interrupts the agent.
                        this.open_menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    } else if ev.keystroke.key == "escape" && !this.finding() && this.store.is_busy() {
                        this.send_interrupt(cx);
                    }
                }))
                .child(
                    round_btn("as-add-file")
                        .group("as-add-file")
                        .aria_label("Mention a file")
                        .hover(|h| h.bg(hover))
                        .active(|s| s.bg(tokens::press()))
                        .on_click(cx.listener(|this, _, window, cx| this.add_file(window, cx)))
                        .child(icon(Icon::Plus, px(18.), dim).group_hover("as-add-file", move |s| s.text_color(fg))),
                )
                .child({
                    // Little text shares the line with the words; more of it takes the width. A pane
                    // narrower than that shrinks the words' room.
                    let room = if self.store.composer_draft.chars().count() > 20 { 340. } else { 150. };
                    div().flex_grow(1.).flex_shrink(1.).flex_basis(px(room)).min_w(px(0.)).child(Textarea::new(&self.composer))
                })
                .child(controls),
        )
    }

    /// Starts a file mention at the end of the draft, which lists the files to pick from.
    fn add_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |input, cx| {
            let text = input.value();
            input.set_selected_range(text.len()..text.len(), cx);
            let apart = text.chars().next_back().is_none_or(char::is_whitespace);
            input.insert(if apart { "@" } else { " @" }, window, cx);
            input.focus(window, cx);
        });
        self.store.composer_draft = self.composer.read(cx).value().to_string();
        cx.notify();
    }

    /// Puts an older (or newer) sent message in the composer. Returns false, changing
    /// nothing, unless the draft is empty or is still the message last recalled. An empty
    /// draft starts again from the newest message.
    fn recall(&mut self, older: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let history: Vec<String> = self
            .store
            .blocks
            .iter()
            .rev()
            .filter_map(|b| match &b.kind {
                BlockKind::User { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        let draft = self.store.composer_draft.as_str();
        if draft.is_empty() {
            self.recall_ix = None;
        } else if !self
            .recall_ix
            .and_then(|i| history.get(i))
            .is_some_and(|h| h == draft && !h.contains('\n'))
        {
            // A recalled multi-line message keeps Up and Down for moving between its lines.
            // The draft is your own writing: leave it and the cursor keys alone.
            self.recall_ix = None;
            return false;
        }
        let Some(next) = next_recall(history.len(), self.recall_ix, older) else {
            return false;
        };
        let text = next.and_then(|i| history.get(i)).cloned().unwrap_or_default();
        self.recall_ix = next;
        self.composer.update(cx, |input, cx| input.set_value(&text, window, cx));
        self.store.composer_draft = text;
        cx.notify();
        true
    }

    /// What the agent is doing now, from the newest unfinished block: "Running cargo test",
    /// "Thinking", "Writing". Only the last few blocks are looked at.
    fn current_step(&self) -> String {
        for block in self.store.blocks.iter().rev().take(8) {
            match &block.kind {
                BlockKind::ToolCall(node) if !node.complete => {
                    return tool_doing(&node.name, &node.target_summary().unwrap_or_default());
                }
                BlockKind::Thinking { complete: false, .. } => return "Thinking".into(),
                BlockKind::AssistantText { complete: false, .. } => return "Writing".into(),
                _ => {}
            }
        }
        "Working".into()
    }
}

/// The next history position for Up (`older`) or Down: `Some(Some(i))` shows message `i`
/// (0 = newest), `Some(None)` goes back to an empty draft, `None` means the key does nothing.
fn next_recall(len: usize, current: Option<usize>, older: bool) -> Option<Option<usize>> {
    match (current, older) {
        (_, true) if len == 0 => None,
        (None, true) => Some(Some(0)),
        (Some(i), true) => Some(Some((i + 1).min(len - 1))),
        (None, false) => None,
        (Some(0), false) => Some(None),
        (Some(i), false) => Some(Some(i - 1)),
    }
}

/// How long a Stop may take before the button comes back.
pub(super) const STOP_AGAIN_SECS: u64 = 5;

/// "Running cargo test · 0:42". No timer until the first second has passed.
fn status_text(step: String, secs: Option<u64>) -> String {
    match secs {
        Some(s) if s > 0 => format!("{step} · {}", elapsed(s)),
        _ => step,
    }
}

/// "0:42", "12:05", "1:02:03".
fn elapsed(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Present-tense step for a running tool. Unknown tools keep their own name (through `vis`).
fn tool_doing(name: &str, target: &str) -> String {
    let target = vis(target);
    let verb = match name {
        "Read" => "Reading",
        "Grep" | "Glob" => "Searching",
        "LS" => "Listing",
        "Edit" | "MultiEdit" | "NotebookEdit" => "Editing",
        "Write" => "Writing",
        "Bash" => "Running",
        "WebFetch" => "Fetching",
        "WebSearch" => "Searching the web for",
        "Task" | "Agent" => "Running an agent:",
        "TodoWrite" => return "Updating the plan".into(),
        _ => return format!("Running {}", vis(name)),
    };
    if target.is_empty() { verb.trim_end_matches(':').to_owned() } else { format!("{verb} {target}") }
}

/// Lead word for a queued message: a steer goes in mid-turn, anything else waits its turn.
fn queued_lead(behavior: &str) -> &'static str {
    if behavior == "steer" { "Steering:" } else { "Next:" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_given_back_goes_before_what_is_being_written() {
        assert_eq!(give_back(vec!["a".into(), "b".into()], "half a thought"), "a\n\nb\n\nhalf a thought");
        assert_eq!(give_back(vec!["a".into()], "  "), "a");
    }

    #[test]
    fn history_walks_back_and_forth() {
        assert_eq!(next_recall(0, None, true), None);
        assert_eq!(next_recall(3, None, true), Some(Some(0)));
        assert_eq!(next_recall(3, Some(0), true), Some(Some(1)));
        assert_eq!(next_recall(3, Some(2), true), Some(Some(2)));
        assert_eq!(next_recall(3, Some(2), false), Some(Some(1)));
        assert_eq!(next_recall(3, Some(0), false), Some(None));
        assert_eq!(next_recall(3, None, false), None);
    }

    #[test]
    fn status_line_reads_step_and_time() {
        assert_eq!(status_text("Working".into(), None), "Working");
        assert_eq!(status_text("Working".into(), Some(0)), "Working");
        assert_eq!(status_text("Thinking".into(), Some(42)), "Thinking · 0:42");
        assert_eq!(elapsed(725), "12:05");
        assert_eq!(elapsed(3723), "1:02:03");
        assert_eq!(tool_doing("Bash", "cargo test"), "Running cargo test");
        assert_eq!(tool_doing("Task", ""), "Running an agent");
        assert_eq!(tool_doing("mcp__x", "q"), "Running mcp__x");
        assert!(!tool_doing("ev\u{202e}il", "").contains('\u{202e}'));
    }

    #[test]
    fn queued_rows_say_when_they_go_in() {
        assert_eq!(queued_lead("steer"), "Steering:");
        assert_eq!(queued_lead("followUp"), "Next:");
    }
}
