//! FORK(textview-scroll): what a host needs to scroll a [`TextView`] to a
//! place in its Markdown source and to say where it is scrolled.
//!
//! A scrollable view lays its top-level blocks out as the rows of a
//! `gpui::list`, one row per block, so a source offset maps to a row through
//! the blocks' source spans. Everything here reads the last parse that
//! landed, as [`TextViewState::rendered_text`] does: check that its
//! [`source`](super::RenderedText::source) is the text you hold before
//! trusting an offset.
//!
//! [`TextView`]: super::TextView

use std::ops::Range;

use gpui::{App, ElementId, Entity, SharedString, Window};

use super::{TextViewState, node::BlockNode};

impl TextViewState {
    /// FORK(textview-scroll): the source of the last parse that landed, the
    /// text block offsets index.
    pub fn fork_parsed_source(&self) -> &SharedString {
        &self.parsed_content.document.source
    }

    /// FORK(textview-scroll): the top-level block (the row of a scrollable
    /// view's list) that holds `byte`, a UTF-8 offset of the parsed source.
    /// Source between two blocks belongs to the block before it.
    pub fn fork_block_at_source(&self, byte: usize) -> Option<usize> {
        block_at(&self.parsed_content.document.blocks, block_span, byte)
    }

    /// FORK(textview-scroll): where block `ix` starts in the parsed source,
    /// or where the nearest block before it with a known span starts.
    pub fn fork_block_source_start(&self, ix: usize) -> Option<usize> {
        block_start(&self.parsed_content.document.blocks, block_span, ix)
    }
}

fn block_span(block: &BlockNode) -> Option<Range<usize>> {
    block.span().map(|span| span.start..span.end)
}

/// FORK(textview-scroll): the state a [`TextView`](super::TextView) built
/// with an id (`TextView::markdown(id, ..)` or `TextView::html(id, ..)`)
/// keeps, looked up the way the view does in `request_layout`.
///
/// Call it while drawing, from the element that holds the view, outside the
/// view's own id: this pushes `id` itself. Before the view's first layout
/// this creates the state, which the view then adopts.
pub fn fork_text_view_state(
    id: &ElementId,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextViewState> {
    let key = SharedString::from(format!("{id}/state"));
    window.with_id(id.clone(), |window| {
        window.use_keyed_state(key, cx, |_, cx| TextViewState::markdown("", cx))
    })
}

/// The last block whose span starts at or before `byte`. Blocks without a
/// span are skipped.
fn block_at<T>(
    blocks: &[T],
    span: impl Fn(&T) -> Option<Range<usize>>,
    byte: usize,
) -> Option<usize> {
    blocks
        .iter()
        .rposition(|block| span(block).is_some_and(|span| span.start <= byte))
        .or_else(|| blocks.iter().position(|block| span(block).is_some()))
}

/// The start of block `ix`, or of the nearest block before it with a span,
/// or 0 when none before it has one. Walks back only over blocks without a
/// span, so a frame that asks for the top row costs no more than that.
fn block_start<T>(
    blocks: &[T],
    span: impl Fn(&T) -> Option<Range<usize>>,
    ix: usize,
) -> Option<usize> {
    if ix >= blocks.len() {
        return None;
    }
    Some(
        blocks[..=ix]
            .iter()
            .rev()
            .find_map(|block| span(block).map(|span| span.start))
            .unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    fn block_at(spans: &[Option<Range<usize>>], byte: usize) -> Option<usize> {
        super::block_at(spans, Clone::clone, byte)
    }

    fn block_start(spans: &[Option<Range<usize>>], ix: usize) -> Option<usize> {
        super::block_start(spans, Clone::clone, ix)
    }

    #[test]
    fn a_source_offset_maps_to_the_block_holding_it() {
        // "# A\n\npara\n\n- x\n": heading 0..3, paragraph 5..9, list 11..15.
        let spans = [Some(0..3), Some(5..9), Some(11..15)];
        assert_eq!(block_at(&spans, 0), Some(0));
        assert_eq!(block_at(&spans, 2), Some(0));
        // The blank line between blocks belongs to the block before it.
        assert_eq!(block_at(&spans, 4), Some(0));
        assert_eq!(block_at(&spans, 5), Some(1));
        assert_eq!(block_at(&spans, 14), Some(2));
        // Past the end: the last block.
        assert_eq!(block_at(&spans, 99), Some(2));
        assert_eq!(block_at(&[], 0), None);
    }

    #[test]
    fn blocks_without_spans_are_skipped() {
        let spans = [None, Some(4..8), None, Some(12..16)];
        // Before the first span: the first block that has one.
        assert_eq!(block_at(&spans, 0), Some(1));
        assert_eq!(block_at(&spans, 10), Some(1));
        assert_eq!(block_at(&spans, 12), Some(3));
        assert_eq!(block_start(&spans, 0), Some(0));
        assert_eq!(block_start(&spans, 2), Some(4));
        assert_eq!(block_start(&spans, 3), Some(12));
        assert_eq!(block_start(&spans, 4), None);
    }
}
