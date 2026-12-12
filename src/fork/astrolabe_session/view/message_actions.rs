//! FORK(astrolabe-session): Actions under a finished message, shown when the pointer is over it.
//! Today that is Copy; edit, retry and fork join here once the relay can do them.
//! Agent text is copied with hidden characters dropped, as the pane draws it; your own
//! messages are copied exactly as sent, so emoji sequences survive.

use super::*;

impl SessionView {
    /// Adds the action row under a message. The row is always there (20 px), so a message
    /// keeps its height when it finishes and the virtual list never re-measures it.
    /// `copy_block` is the `store.blocks` index to copy lazily on click; `None` shows `pending`
    /// (or nothing) in the same space. `align_end` puts the row under your right-hand bubbles.
    pub(super) fn with_message_actions(
        &self,
        block_id: u64,
        copy_block: Option<usize>,
        pending: Option<&'static str>,
        align_end: bool,
        message: gpui::Div,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dim = crate::settings::color("dim");
        let group: SharedString = format!("as-msg-{block_id}").into();
        let copied = self.copied_block == Some(block_id);
        let mut row = div().flex().flex_row().items_center().when(align_end, |d| d.justify_end()).h(px(20.));
        row = match copy_block {
            Some(block_index) => row.child(
                div()
                    .opacity(if copied { 1. } else { 0. })
                    .group_hover(group.clone(), |s| s.opacity(1.))
                    .child(
                        action_button(ElementId::Name(format!("as-copy-{block_id}").into()), if copied { "Copied" } else { "Copy" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let Some(block) = this.store.blocks.get(block_index) else {
                                    return;
                                };
                                let text = match &block.kind {
                                    BlockKind::User { text, .. } => text.clone(),
                                    BlockKind::AssistantText { text, .. } => strip_invisible(text),
                                    _ => return,
                                };
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                                this.copied_block = Some(block_id);
                                cx.notify();
                            })),
                    ),
            ),
            None => row.when_some(pending, |d, p| d.child(div().text_size(tokens::text::META).text_color(dim).child(p))),
        };
        message.group(group).child(row).into_any_element()
    }
}

fn action_button(id: ElementId, label: &'static str) -> gpui::Stateful<gpui::Div> {
    let dim = crate::settings::color("dim");
    let fg = crate::settings::color("foreground");
    let hover = crate::settings::color("hover");
    div()
        .id(id)
        .px(px(6.))
        .h(px(20.))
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
