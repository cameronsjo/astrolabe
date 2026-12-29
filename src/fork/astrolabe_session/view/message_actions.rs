//! FORK(astrolabe-session): Actions under a finished message, shown when the pointer is over it.
//! Today that is Copy; edit, retry and fork join here once the relay can do them.
//! Agent text is copied with hidden characters dropped, as the pane draws it; your own
//! messages are copied exactly as sent, so emoji sequences survive.

use super::*;
use crate::fork::text_menu;
use gpui::MouseButton;
use std::rc::Rc;

/// How tall the row of actions under a message is.
const ACTIONS: f32 = 18.;

impl SessionView {
    /// Adds the action row under a message. The row is always there ([`ACTIONS`] tall), so a message
    /// keeps its height when it finishes and the virtual list never re-measures it.
    /// `copy_block` is the `store.blocks` index to copy lazily on click; `note` (when
    /// it was sent, or that it is being sent) always shows beside it. `align_end` puts the row under your right-hand bubbles.
    pub(super) fn with_message_actions(
        &self,
        block_id: u64,
        copy_block: Option<usize>,
        note: Option<String>,
        align_end: bool,
        message: gpui::Div,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dim = crate::settings::color("dim");
        let group: SharedString = format!("as-msg-{block_id}").into();
        let copied = self.copied_block == Some(block_id);
        let mut row = div().flex().flex_row().items_center().when(align_end, |d| d.justify_end()).h(px(ACTIONS));
        row = match copy_block {
            Some(block_index) => row.child(
                div()
                    // The id is what makes gpui redraw when the pointer enters the message.
                    .id(ElementId::Name(format!("as-copy-show-{block_id}").into()))
                    .opacity(if copied { 1. } else { 0. })
                    .group_hover(group.clone(), |s| s.opacity(1.))
                    .child(
                        action_button(ElementId::Name(format!("as-copy-{block_id}").into()), if copied { "Copied" } else { "Copy" })
                            .on_click(cx.listener(move |this, _, _, cx| this.copy_message(block_id, block_index, cx))),
                    ),
            ),
            None => row,
        };
        row = row.px(px(10.)).gap(px(4.)).when_some(note, |d, note| d.child(div().px(px(4.)).text_size(tokens::text::META).text_color(dim).child(note)));
        message
            .group(group)
            .when_some(copy_block, |el, block_index| {
                let this = cx.weak_entity();
                el.on_mouse_down(MouseButton::Right, move |ev, window, cx| text_menu::offer(message_offers(&this, block_id, block_index), ev.position, window, cx))
            })
            .child(row)
            .into_any_element()
    }

    /// What Copy and Quote take from a message.
    fn message_text(&self, block_index: usize) -> Option<String> {
        match &self.store.blocks.get(block_index)?.kind {
            BlockKind::User { text, .. } => Some(text.clone()),
            BlockKind::AssistantText { text, .. } => Some(strip_invisible(text)),
            _ => None,
        }
    }

    fn copy_message(&mut self, block_id: u64, block_index: usize, cx: &mut Context<Self>) {
        let Some(text) = self.message_text(block_index) else { return };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.copied_block = Some(block_id);
        cx.notify();
    }

    /// Puts `words` after the draft and gives the message box the keyboard. Nothing is sent.
    pub(super) fn add_to_draft(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.composer.read(cx).value().to_string();
        let text = if draft.trim().is_empty() { words.to_owned() } else { format!("{}\n\n{words}", draft.trim_end()) };
        self.set_draft(text, window, cx);
    }

    /// Puts `words`, or the whole message, under the draft as a quote and gives the message box
    /// the keyboard. Nothing is sent.
    fn quote_message(&mut self, block_index: usize, words: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(words) = words.or_else(|| self.message_text(block_index)) else { return };
        let text = quoted(&words, &self.composer.read(cx).value());
        self.set_draft(text, window, cx);
    }

    fn set_draft(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |input, cx| {
            input.set_value(&text, window, cx);
            let end = input.value().len();
            input.set_selected_range(end..end, cx);
            input.focus(window, cx);
        });
        self.store.composer_draft = text;
        cx.notify();
    }
}

/// A message's own items in the right-click menu (`fork::text_menu`).
fn message_offers(this: &gpui::WeakEntity<SessionView>, block_id: u64, block_index: usize) -> [text_menu::Offer; 2] {
    let (copy, quote) = (this.clone(), this.clone());
    [
        text_menu::Offer {
            label: "Copy message".into(),
            run: Rc::new(move |_, _, cx| {
                let _ = copy.update(cx, |this, cx| this.copy_message(block_id, block_index, cx));
            }),
        },
        text_menu::Offer {
            label: "Quote in reply".into(),
            run: Rc::new(move |words, window, cx| {
                let _ = quote.update(cx, |this, cx| this.quote_message(block_index, words, window, cx));
            }),
        },
    ]
}

/// `words` as a Markdown quote, after whatever was already written.
fn quoted(words: &str, draft: &str) -> String {
    let quote: String = words.trim().lines().map(|line| format!("> {line}").trim_end().to_owned() + "\n").collect();
    let draft = draft.trim_end();
    if draft.is_empty() { format!("{quote}\n") } else { format!("{draft}\n\n{quote}\n") }
}

#[cfg(test)]
mod tests {
    use super::quoted;

    #[test]
    fn a_quote_goes_under_the_draft() {
        assert_eq!(quoted("one\n\ntwo ", ""), "> one\n>\n> two\n\n");
        assert_eq!(quoted("one", "What about this?\n"), "What about this?\n\n> one\n\n");
    }
}

pub(super) fn action_button(id: ElementId, label: &'static str) -> gpui::Stateful<gpui::Div> {
    let dim = crate::settings::color("dim");
    let fg = crate::settings::color("foreground");
    let hover = crate::settings::color("hover");
    div()
        .id(id)
        .px(px(6.))
        .h(px(ACTIONS))
        .flex()
        .items_center()
        .rounded(tokens::radius::CONTROL)
        .cursor_pointer()
        .text_size(tokens::text::META)
        .text_color(dim)
        .hover(|h| h.bg(hover).text_color(fg))
        .active(|s| s.bg(tokens::press()))
        .child(label)
}
