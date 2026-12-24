//! FORK(phrase-marks): finds the phrases a mod gave in a paragraph.
//!
//! A phrase matches whole words in any case, across any run of spaces or line
//! breaks. A curly apostrophe is a straight one, a non-breaking hyphen a plain
//! one, and two hyphens in a row are a dash between words. The list belongs to the
//! mod; this only looks.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

/// How many lists stay ready: each mod has one, so a few are plenty.
const KEPT: usize = 4;

/// The longest paragraph searched, in bytes, as for the word colors: it is
/// searched each time it is drawn.
const MAX_TEXT: usize = 16 * 1024;

/// Phrases by their first word, longest first, as lowercase words.
pub(crate) struct Phrases(HashMap<String, Vec<Vec<String>>>);

thread_local! {
    /// Newest last. A mod hands its list over with every frame.
    static LISTS: RefCell<Vec<(String, Rc<Phrases>)>> = const { RefCell::new(Vec::new()) };
}

/// The phrases of `list`, one a line.
pub(crate) fn phrases(list: &str) -> Rc<Phrases> {
    LISTS.with_borrow_mut(|lists| {
        if let Some((_, phrases)) = lists.iter().find(|(known, _)| known == list) {
            return phrases.clone();
        }
        let phrases = Rc::new(Phrases::new(list));
        if lists.len() == KEPT {
            lists.remove(0);
        }
        lists.push((list.to_owned(), phrases.clone()));
        phrases
    })
}

impl Phrases {
    fn new(list: &str) -> Self {
        let mut by_first: HashMap<String, Vec<Vec<String>>> = HashMap::new();
        for line in list.lines() {
            let mut words = words(line).map(|range| plain(&line[range]));
            if let Some(first) = words.next() {
                by_first.entry(first).or_default().push(words.collect());
            }
        }
        for rests in by_first.values_mut() {
            rests.sort_by_key(|rest| std::cmp::Reverse(rest.len()));
        }
        Self(by_first)
    }

    /// Where they are in `text`, in order and not overlapping.
    pub(crate) fn find(&self, text: &str) -> Vec<Range<usize>> {
        #[cfg(test)]
        SEARCHED.set(text.to_owned());
        if text.len() > MAX_TEXT {
            return Vec::new();
        }
        let words: Vec<_> = words(text).collect();
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(first) = words.get(at) {
            let length = self
                .0
                .get(&plain(&text[first.clone()]))
                .and_then(|rests| {
                    rests.iter().find(|rest| {
                        rest.iter().enumerate().all(|(n, word)| {
                            let Some(next) = words.get(at + n + 1) else {
                                return false;
                            };
                            text[words[at + n].end..next.start]
                                .chars()
                                .all(char::is_whitespace)
                                && plain(&text[next.clone()]) == *word
                        })
                    })
                })
                .map(Vec::len);
            if let Some(length) = length {
                found.push(first.start..words[at + length].end);
                at += length;
            }
            at += 1;
        }
        found
    }
}

/// The words of `text`: letters and digits, with the hyphens and apostrophes
/// between them.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> {
    let joins = |c: char| matches!(c, '-' | '\u{2011}' | '\'' | '’');
    let mut from = 0;
    std::iter::from_fn(move || {
        let start = from + text[from..].find(char::is_alphanumeric)?;
        let rest = &text[start..];
        let mut last = ' ';
        let end = rest
            .find(|c: char| {
                let dash = c == '-' && last == '-';
                last = c;
                dash || (!c.is_alphanumeric() && !joins(c))
            })
            .unwrap_or(rest.len());
        from = start + end;
        Some(start..start + rest[..end].trim_end_matches(joins).len())
    })
}

#[cfg(test)]
thread_local! {
    static SEARCHED: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Whether `text` was the last one searched.
#[cfg(test)]
pub(crate) fn searched(text: &str) -> bool {
    SEARCHED.with_borrow(|last| last == text)
}

fn plain(word: &str) -> String {
    word.replace('’', "'")
        .replace('\u{2011}', "-")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found<'a>(list: &str, text: &'a str) -> Vec<&'a str> {
        phrases(list)
            .find(text)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn phrases_match_whole_words_in_any_case_and_across_lines() {
        let list = "delve into\nit's worth noting\ncutting-edge\n\n  \nrobust";
        assert_eq!(
            found(
                list,
                "It’s worth\n noting: we Delve  into robustness, a “cutting-edge” and robust thing."
            ),
            [
                "It’s worth\n noting",
                "Delve  into",
                "cutting-edge",
                "robust"
            ]
        );
        assert!(found(list, "delve, into; it's worth. Noting; edge cutting").is_empty());
        assert_eq!(
            found(list, "It works--delve into cutting\u{2011}edge--robust--"),
            ["delve into", "cutting\u{2011}edge", "robust"]
        );
        assert!(found(list, &"robust ".repeat(MAX_TEXT / 7 + 1)).is_empty());
        assert!(found(list, "").is_empty());
        assert!(found("", "anything at all").is_empty());
    }

    #[test]
    fn the_longest_phrase_wins_and_none_overlap() {
        let list = "at the end\nat the end of the day\nthe day";
        assert_eq!(
            found(list, "At the end of the day, at the end of a day. The day"),
            ["At the end of the day", "at the end", "The day"]
        );
        assert_eq!(found(list, "at the end of"), ["at the end"]);
    }

    #[test]
    fn a_list_is_read_once_and_old_ones_are_let_go() {
        let first = phrases("one");
        assert!(Rc::ptr_eq(&first, &phrases("one")));
        for n in 0..KEPT {
            phrases(&format!("list {n}"));
        }
        assert_eq!(LISTS.with_borrow(Vec::len), KEPT);
        assert!(!Rc::ptr_eq(&first, &phrases("one")));
    }
}
