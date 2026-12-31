//! FORK(find): where some words stand in the text a [`TextView`] shows, for a
//! host's own Find.
//!
//! It searches the rendered text, so a link's address or a heading's `#` never
//! matches and `**bold** word` does. Case makes no difference, and any blank
//! matches any other, so words around a line break are found.
//!
//! [`TextView`]: super::TextView

use std::{ops::Range, sync::Arc};

use gpui::EntityId;

use super::{RenderedText, format, markdown_ext::MarkdownExtensions, node::NodeContext};

/// The text a Markdown [`TextView`](super::TextView) of `source` draws, without
/// a view, so on any thread. Its ranges fit such a view's own
/// [`rendered_text`](super::TextViewState::rendered_text). `raw_html` as in
/// [`TextView::markdown_raw_html`](super::TextView::markdown_raw_html).
pub fn fork_render_markdown(source: &str, raw_html: bool) -> Option<RenderedText> {
    let mut cx = NodeContext {
        markdown_extensions: Arc::new(MarkdownExtensions::default().raw_html(raw_html)),
        ..NodeContext::default()
    };
    let document = format::markdown::parse(source, &mut cx).ok()?;
    Some(RenderedText::new(EntityId::from(0), 0, document, Arc::default()))
}

impl RenderedText {
    /// The first `most` places of `words`, in order, as byte ranges of
    /// [`Self::as_str`].
    pub fn fork_find(&self, words: &str, most: usize) -> Vec<Range<usize>> {
        fork_find_in(self.as_str(), words, most)
    }

    /// The smallest range of [`Self::source`] that holds all `range` of the
    /// rendered text came from, the opposite of
    /// [`range_for_source`](Self::range_for_source). `None` for text with no
    /// known source, such as a separator between blocks.
    pub fn fork_source_of(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let map = &self.index().source_map;
        // In the order of the text, so what `range` touches stands together.
        let from = map.partition_point(|part| part.rendered.end <= range.start);
        map[from..]
            .iter()
            .take_while(|part| part.rendered.start < range.end)
            .map(|part| {
                if !part.linear {
                    return part.source.clone();
                }
                let start = range.start.max(part.rendered.start) - part.rendered.start;
                let end = range.end.min(part.rendered.end) - part.rendered.start;
                part.source.start + start..part.source.start + end
            })
            .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
            .filter(|range| self.source().get(range.clone()).is_some())
    }
}

/// The first `most` places of `words` in `text`, as byte ranges, none over another.
pub fn fork_find_in(text: &str, words: &str, most: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if words.is_empty() {
        return found;
    }
    if text.is_ascii() && words.is_ascii() {
        let (text, words) = (text.as_bytes(), words.as_bytes());
        let same = |a: u8, b: u8| a.eq_ignore_ascii_case(&b) || a.is_ascii_whitespace() && b.is_ascii_whitespace();
        let mut at = 0;
        while found.len() < most && at + words.len() <= text.len() {
            if text[at..].iter().zip(words).all(|(a, b)| same(*a, *b)) {
                found.push(at..at + words.len());
                at += words.len();
            } else {
                at += 1;
            }
        }
        return found;
    }
    // A capital can be more letters when small, so each keeps where it came from.
    let small = |c: char| if c.is_whitespace() { ' ' } else { c };
    let words: Vec<char> = words.chars().flat_map(char::to_lowercase).map(small).collect();
    let letters: Vec<(usize, usize, char)> = text
        .char_indices()
        .flat_map(|(at, c)| c.to_lowercase().map(move |l| (at, at + c.len_utf8(), small(l))))
        .collect();
    let mut at = 0;
    while found.len() < most && at + words.len() <= letters.len() {
        if letters[at..].iter().zip(&words).all(|((.., a), b)| a == b) {
            let last = at + words.len() - 1;
            found.push(letters[at].0..letters[last].1);
            at = last + 1;
            // The rest of a letter that was found is no new place.
            while at < letters.len() && letters[at].0 < letters[last].1 {
                at += 1;
            }
        } else {
            at += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::fork_find_in;

    #[test]
    fn words_are_found_in_any_case_and_over_a_line_break() {
        assert_eq!(fork_find_in("Red green\nred", "RED", 9), [0..3, 10..13]);
        assert_eq!(fork_find_in("Red green\nred", "green red", 9), [4..13]);
        assert_eq!(fork_find_in("aaaa", "aa", 9), [0..2, 2..4]);
        assert_eq!(fork_find_in("aaaa", "a", 3).len(), 3);
        assert!(fork_find_in("abc", "", 9).is_empty() && fork_find_in("a", "abc", 9).is_empty());
    }

    #[test]
    fn letters_of_any_width_keep_their_places() {
        assert_eq!(fork_find_in("“É” é", "é", 9), [3..5, 9..11]);
        // The Turkish capital İ is two letters when small.
        let found = fork_find_in("aİb i", "i", 9);
        assert!(found.iter().all(|r| "aİb i".get(r.clone()).is_some()), "{found:?}");
        assert_eq!(found, [1..3, 5..6]);
    }
}
