// FORK(spellcheck): Native macOS NSSpellChecker integration for TextareaState
// with a no-op stub on non-macOS targets and a backend seam for deterministic tests.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::Task;

/// Maximum number of spelling suggestions offered in the context menu.
pub(crate) const MAX_GUESSES: usize = 5;

/// Debounce delay before running spell checking after an edit.
pub(crate) const SPELLCHECK_DEBOUNCE: Duration = Duration::from_millis(250);

/// Trait seam over the platform spell checker so tests can exercise menu
/// actions and word learning without mutating the user's real dictionary.
pub(crate) trait SpellCheckBackend {
    /// Return UTF-8 byte ranges in `text` that are misspelled.
    fn check_text(&mut self, text: &str) -> Vec<Range<usize>>;

    /// Return up to [`MAX_GUESSES`] suggested replacements for `range` (UTF-8
    /// byte range) in `text`.
    fn guesses_for_range(&mut self, text: &str, range: Range<usize>) -> Vec<String>;

    /// Add `word` to the user's learned dictionary.
    fn learn_word(&mut self, word: &str);
}

/// Per-textarea spell-checking state. Kept separate from LSP `DiagnosticSet`
/// and owner-authored `TextDecoration` collections so ranges never collide.
pub(crate) struct SpellcheckState {
    enabled: bool,
    misspelled_ranges: Vec<Range<usize>>,
    revision: u64,
    task: Task<()>,
    backend: Rc<RefCell<dyn SpellCheckBackend>>,
}

impl Default for SpellcheckState {
    fn default() -> Self {
        Self {
            // FORK(spellcheck): TextareaState defaults to spell-checking enabled.
            enabled: true,
            misspelled_ranges: Vec::new(),
            revision: 0,
            task: Task::ready(()),
            backend: Rc::new(RefCell::new(PlatformSpellChecker::new())),
        }
    }
}

impl SpellcheckState {
    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) -> bool {
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        self.revision = self.revision.wrapping_add(1);
        self.task = Task::ready(());
        if !enabled {
            let had_ranges = !self.misspelled_ranges.is_empty();
            self.misspelled_ranges.clear();
            return had_ranges;
        }
        true
    }

    pub(crate) fn misspelled_ranges(&self) -> &[Range<usize>] {
        &self.misspelled_ranges
    }

    pub(crate) fn bump_revision(&mut self) -> u64 {
        self.revision = self.revision.wrapping_add(1);
        self.revision
    }

    pub(crate) fn set_task(&mut self, task: Task<()>) {
        self.task = task;
    }

    pub(crate) fn clear_ranges(&mut self) -> bool {
        self.revision = self.revision.wrapping_add(1);
        self.task = Task::ready(());
        if self.misspelled_ranges.is_empty() {
            return false;
        }
        self.misspelled_ranges.clear();
        true
    }

    /// Shift or drop cached misspelled ranges to follow a UTF-8 edit.
    pub(crate) fn adjust_for_edit(&mut self, edit: &Range<usize>, new_len: usize) {
        self.revision = self.revision.wrapping_add(1);
        if self.misspelled_ranges.is_empty() {
            return;
        }
        let old_len = edit.end.saturating_sub(edit.start);
        let delta = new_len as isize - old_len as isize;
        let mut adjusted = Vec::with_capacity(self.misspelled_ranges.len());
        for range in self.misspelled_ranges.drain(..) {
            if range.end < edit.start {
                // Strictly before the edit.
                adjusted.push(range);
            } else if range.start > edit.end {
                // Strictly after the edit; shift by length delta.
                let start = (range.start as isize).saturating_add(delta);
                let end = (range.end as isize).saturating_add(delta);
                if start >= 0 && end > start {
                    adjusted.push((start as usize)..(end as usize));
                }
            }
            // Otherwise the edit touches or overlaps the range; drop it until
            // the next check re-evaluates the modified word.
        }
        self.misspelled_ranges = adjusted;
    }

    /// Replace all cached misspelled ranges if `expected_revision` still matches.
    /// Returns `true` when the stored ranges changed.
    pub(crate) fn apply_results(&mut self, expected_revision: u64, ranges: Vec<Range<usize>>) -> bool {
        if !self.enabled || self.revision != expected_revision {
            return false;
        }
        if self.misspelled_ranges == ranges {
            return false;
        }
        self.misspelled_ranges = ranges;
        true
    }

    /// Run spell checking synchronously against `text` and update cached ranges.
    /// Returns `true` when the stored ranges changed.
    pub(crate) fn check_now(&mut self, text: &str) -> bool {
        if !self.enabled {
            return self.clear_ranges();
        }
        let revision = self.bump_revision();
        self.task = Task::ready(());
        let ranges = self.backend.borrow_mut().check_text(text);
        self.apply_results(revision, ranges)
    }

    pub(crate) fn backend(&self) -> Rc<RefCell<dyn SpellCheckBackend>> {
        self.backend.clone()
    }

    /// Find the cached misspelled range covering `offset` (UTF-8 byte offset).
    pub(crate) fn misspelled_range_at(&self, offset: usize) -> Option<Range<usize>> {
        if !self.enabled {
            return None;
        }
        self.misspelled_ranges
            .iter()
            .find(|range| range.contains(&offset))
            .cloned()
    }

    /// Return up to [`MAX_GUESSES`] replacement suggestions for `range`.
    pub(crate) fn guesses_for_range(&self, text: &str, range: Range<usize>) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let mut guesses = self.backend.borrow_mut().guesses_for_range(text, range);
        guesses.truncate(MAX_GUESSES);
        guesses
    }

    /// Learn `word` in the backend dictionary.
    pub(crate) fn learn_word(&self, word: &str) {
        if word.is_empty() {
            return;
        }
        self.backend.borrow_mut().learn_word(word);
    }

    #[cfg(test)]
    pub(crate) fn set_backend(&mut self, backend: Rc<RefCell<dyn SpellCheckBackend>>) {
        self.backend = backend;
        self.misspelled_ranges.clear();
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Convert a UTF-16 code-unit range to a UTF-8 byte range in `text`.
///
/// Returns `None` if either boundary falls outside `text` or inside a
/// UTF-16 surrogate pair (not on a UTF-8 char boundary).
#[cfg(any(target_os = "macos", test))]
pub(crate) fn utf16_range_to_utf8_range(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    if range.start > range.end {
        return None;
    }
    let start = utf16_offset_to_utf8_offset(text, range.start)?;
    let end = utf16_offset_to_utf8_offset(text, range.end)?;
    Some(start..end)
}

/// Convert a UTF-8 byte range to a UTF-16 code-unit range in `text`.
///
/// Returns `None` if either boundary is out of bounds or not on a UTF-8
/// char boundary.
pub(crate) fn utf8_range_to_utf16_range(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    if range.start > range.end || range.end > text.len() {
        return None;
    }
    if !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end) {
        return None;
    }
    let start = text[..range.start].encode_utf16().count();
    let end = start + text[range.start..range.end].encode_utf16().count();
    Some(start..end)
}

#[cfg(any(target_os = "macos", test))]
fn utf16_offset_to_utf8_offset(text: &str, target_utf16: usize) -> Option<usize> {
    let mut utf16 = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if utf16 == target_utf16 {
            return Some(byte_idx);
        }
        utf16 += ch.len_utf16();
        if utf16 > target_utf16 {
            // Landed in the middle of a surrogate pair.
            return None;
        }
    }
    (utf16 == target_utf16).then_some(text.len())
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ops::Range;

    use objc2::encode::{Encode, Encoding, RefEncode};
    use objc2::msg_send;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSString;

    use super::{MAX_GUESSES, SpellCheckBackend, utf8_range_to_utf16_range, utf16_range_to_utf8_range};

    /// `NSNotFound` on 64-bit Apple platforms (`NSIntegerMax`).
    const NS_NOT_FOUND: usize = isize::MAX as usize;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct NSRange {
        location: usize,
        length: usize,
    }

    unsafe impl Encode for NSRange {
        const ENCODING: Encoding =
            Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]);
    }

    unsafe impl RefEncode for NSRange {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
    }

    fn shared_spell_checker() -> Option<*mut AnyObject> {
        let cls = AnyClass::get(c"NSSpellChecker")?;
        let checker: *mut AnyObject = unsafe { msg_send![cls, sharedSpellChecker] };
        (!checker.is_null()).then_some(checker)
    }

    fn is_main_thread() -> bool {
        let Some(cls) = AnyClass::get(c"NSThread") else {
            return false;
        };
        unsafe { msg_send![cls, isMainThread] }
    }

    /// Owns one `NSSpellChecker` document tag for the lifetime of a textarea.
    struct SpellDocumentTag(isize);

    impl SpellDocumentTag {
        fn allocate() -> Option<Self> {
            let cls = AnyClass::get(c"NSSpellChecker")?;
            let tag: isize = unsafe { msg_send![cls, uniqueSpellDocumentTag] };
            Some(Self(tag))
        }

        fn as_raw(&self) -> isize {
            self.0
        }
    }

    impl Drop for SpellDocumentTag {
        fn drop(&mut self) {
            // AppKit requires `closeSpellDocumentWithTag:` on the main thread.
            if !is_main_thread() {
                return;
            }
            if let Some(checker) = shared_spell_checker() {
                unsafe {
                    let _: () = msg_send![checker, closeSpellDocumentWithTag: self.0];
                }
            }
        }
    }

    pub(super) struct PlatformSpellChecker {
        tag: Option<SpellDocumentTag>,
    }

    impl PlatformSpellChecker {
        pub(super) fn new() -> Self {
            Self { tag: None }
        }

        fn ensure_tag(&mut self) -> Option<isize> {
            if self.tag.is_none() {
                self.tag = SpellDocumentTag::allocate();
            }
            self.tag.as_ref().map(SpellDocumentTag::as_raw)
        }
    }

    fn preferred_language(checker: *mut AnyObject) -> *mut AnyObject {
        // FORK(spellcheck): `language: nil` with `automaticallyIdentifiesLanguages = YES`
        // causes AppleSpell on macOS to skip misspellings in short strings (e.g.
        // returning NSNotFound for "speling misstake" and "😀 teh" or skipping
        // "teh" in "teh quikc") once dynamic-counts.dat is populated. Using
        // `[checker language]` respects the user's active macOS spelling language
        // while avoiding short-string misdetection.
        unsafe { msg_send![checker, language] }
    }

    impl SpellCheckBackend for PlatformSpellChecker {
        fn check_text(&mut self, text: &str) -> Vec<Range<usize>> {
            if text.is_empty() {
                return Vec::new();
            }
            let Some(tag) = self.ensure_tag() else {
                return Vec::new();
            };
            autoreleasepool(|_| {
                let Some(checker) = shared_spell_checker() else {
                    return Vec::new();
                };
                let language = preferred_language(checker);
                let text_utf16_len = text.encode_utf16().count();
                let ns_text = NSString::from_str(text);
                let mut offset: usize = 0;
                let mut results = Vec::new();

                while offset < text_utf16_len {
                    let mut word_count: isize = 0;
                    let range: NSRange = unsafe {
                        msg_send![
                            checker,
                            checkSpellingOfString: &*ns_text,
                            startingAt: offset as isize,
                            language: language,
                            wrap: false,
                            inSpellDocumentWithTag: tag,
                            wordCount: &mut word_count,
                        ]
                    };
                    if range.location == NS_NOT_FOUND || range.length == 0 {
                        break;
                    }
                    let Some(end_utf16) = range.location.checked_add(range.length) else {
                        break;
                    };
                    if end_utf16 > text_utf16_len {
                        break;
                    }
                    if let Some(byte_range) =
                        utf16_range_to_utf8_range(text, range.location..end_utf16)
                    {
                        results.push(byte_range);
                    }
                    if end_utf16 <= offset {
                        break;
                    }
                    offset = end_utf16;
                }
                results
            })
        }

        fn guesses_for_range(&mut self, text: &str, range: Range<usize>) -> Vec<String> {
            let Some(utf16) = utf8_range_to_utf16_range(text, range) else {
                return Vec::new();
            };
            let Some(tag) = self.ensure_tag() else {
                return Vec::new();
            };
            autoreleasepool(|_| {
                let Some(checker) = shared_spell_checker() else {
                    return Vec::new();
                };
                let language = preferred_language(checker);
                let ns_text = NSString::from_str(text);
                let ns_range = NSRange {
                    location: utf16.start,
                    length: utf16.end.saturating_sub(utf16.start),
                };
                let guesses: *mut AnyObject = unsafe {
                    msg_send![
                        checker,
                        guessesForWordRange: ns_range,
                        inString: &*ns_text,
                        language: language,
                        inSpellDocumentWithTag: tag,
                    ]
                };
                if guesses.is_null() {
                    return Vec::new();
                }
                let count: usize = unsafe { msg_send![guesses, count] };
                let limit = count.min(MAX_GUESSES);
                let mut out = Vec::with_capacity(limit);
                for i in 0..limit {
                    let item: *mut NSString = unsafe { msg_send![guesses, objectAtIndex: i] };
                    if !item.is_null() {
                        out.push(unsafe { (*item).to_string() });
                    }
                }
                out
            })
        }

        fn learn_word(&mut self, word: &str) {
            autoreleasepool(|_| {
                let Some(checker) = shared_spell_checker() else {
                    return;
                };
                let ns_word = NSString::from_str(word);
                unsafe {
                    let _: () = msg_send![checker, learnWord: &*ns_word];
                }
            });
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use std::ops::Range;

    use super::SpellCheckBackend;

    pub(super) struct PlatformSpellChecker;

    impl PlatformSpellChecker {
        pub(super) fn new() -> Self {
            Self
        }
    }

    impl SpellCheckBackend for PlatformSpellChecker {
        fn check_text(&mut self, _text: &str) -> Vec<Range<usize>> {
            Vec::new()
        }

        fn guesses_for_range(&mut self, _text: &str, _range: Range<usize>) -> Vec<String> {
            Vec::new()
        }

        fn learn_word(&mut self, _word: &str) {}
    }
}

use platform::PlatformSpellChecker;

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    struct FakeBackend {
        misspelled: Vec<String>,
        guesses: Vec<String>,
        learned: Vec<String>,
    }

    impl SpellCheckBackend for FakeBackend {
        fn check_text(&mut self, text: &str) -> Vec<Range<usize>> {
            let mut ranges = Vec::new();
            let mut start = 0;
            for part in text.split_inclusive(|c: char| !c.is_alphanumeric()) {
                let word = part.trim_end_matches(|c: char| !c.is_alphanumeric());
                if !word.is_empty()
                    && !self.learned.iter().any(|w| w == word)
                    && self.misspelled.iter().any(|w| w == word)
                {
                    ranges.push(start..start + word.len());
                }
                start += part.len();
            }
            ranges
        }

        fn guesses_for_range(&mut self, _text: &str, _range: Range<usize>) -> Vec<String> {
            self.guesses.clone()
        }

        fn learn_word(&mut self, word: &str) {
            self.learned.push(word.to_string());
        }
    }

    #[test]
    fn utf16_utf8_conversion_handles_emoji_and_bounds() {
        let text = "😀 teh quikc";
        // '😀' = 4 UTF-8 bytes / 2 UTF-16 units, ' ' = 1 / 1.
        assert_eq!(utf16_range_to_utf8_range(text, 3..6), Some(5..8));
        assert_eq!(&text[5..8], "teh");
        assert_eq!(utf8_range_to_utf16_range(text, 5..8), Some(3..6));

        assert_eq!(utf16_range_to_utf8_range(text, 7..12), Some(9..14));
        assert_eq!(&text[9..14], "quikc");
        assert_eq!(utf8_range_to_utf16_range(text, 9..14), Some(7..12));

        // Mid-surrogate pair must return None, never panic.
        assert_eq!(utf16_range_to_utf8_range(text, 1..3), None);
        assert_eq!(utf16_range_to_utf8_range(text, 0..1), None);

        // Out-of-bounds and inverted ranges must return None.
        assert_eq!(utf16_range_to_utf8_range(text, 0..999), None);
        assert_eq!(utf16_range_to_utf8_range(text, 6..3), None);
        assert_eq!(utf8_range_to_utf16_range(text, 1..5), None);
        assert_eq!(utf8_range_to_utf16_range(text, 0..999), None);
        assert_eq!(utf8_range_to_utf16_range(text, 8..5), None);
    }

    #[test]
    fn adjust_for_edit_shifts_and_drops_overlapping_ranges() {
        let mut state = SpellcheckState::default();
        let backend = Rc::new(RefCell::new(FakeBackend {
            misspelled: vec!["teh".into(), "quikc".into()],
            guesses: vec!["the".into()],
            learned: Vec::new(),
        }));
        state.set_backend(backend);

        assert!(state.check_now("😀 teh quikc"));
        assert_eq!(state.misspelled_ranges(), &[5..8, 9..14]);

        // Inserting "ab" before "teh" shifts both ranges by +2.
        state.adjust_for_edit(&(0..0), 2);
        assert_eq!(state.misspelled_ranges(), &[7..10, 11..16]);

        // Editing inside "teh" drops only "teh", leaving "quikc" shifted by +1.
        state.adjust_for_edit(&(8..9), 2);
        assert_eq!(state.misspelled_ranges(), &[12..17]);
    }

    #[test]
    fn set_enabled_false_clears_ranges_and_learn_word_rechecks() {
        let mut state = SpellcheckState::default();
        let backend = Rc::new(RefCell::new(FakeBackend {
            misspelled: vec!["florb".into()],
            guesses: vec!["1", "2", "3", "4", "5", "6"]
                .into_iter()
                .map(String::from)
                .collect(),
            learned: Vec::new(),
        }));
        state.set_backend(backend);

        assert!(state.check_now("hello florb"));
        assert_eq!(state.misspelled_ranges(), &[6..11]);
        assert_eq!(state.guesses_for_range("hello florb", 6..11).len(), MAX_GUESSES);

        state.learn_word("florb");
        assert!(state.check_now("hello florb"));
        assert!(state.misspelled_ranges().is_empty());

        // Disable clears cached ranges immediately.
        state.misspelled_ranges.push(0..5);
        assert!(state.set_enabled(false));
        assert!(state.misspelled_ranges().is_empty());
        assert!(!state.check_now("hello florb"));
        assert!(state.misspelled_ranges().is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_spellchecker_flags_misspellings_and_returns_guesses() {
        let mut checker = PlatformSpellChecker::new();
        let text = "teh quikc";
        let ranges = checker.check_text(text);
        let words: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert!(
            words.contains(&"teh") && words.contains(&"quikc"),
            "expected NSSpellChecker to flag 'teh' and 'quikc', got ranges={ranges:?} words={words:?}"
        );

        let teh_range = ranges
            .iter()
            .find(|r| &text[(*r).clone()] == "teh")
            .expect("missing range for 'teh'")
            .clone();
        let teh_guesses = checker.guesses_for_range(text, teh_range);
        assert!(
            teh_guesses.iter().any(|g| g.eq_ignore_ascii_case("the")),
            "expected guesses for 'teh' to contain 'the', got {teh_guesses:?}"
        );
        assert!(teh_guesses.len() <= MAX_GUESSES);

        let quikc_range = ranges
            .iter()
            .find(|r| &text[(*r).clone()] == "quikc")
            .expect("missing range for 'quikc'")
            .clone();
        let quikc_guesses = checker.guesses_for_range(text, quikc_range);
        assert!(
            quikc_guesses
                .iter()
                .any(|g| g.eq_ignore_ascii_case("quick")),
            "expected guesses for 'quikc' to contain 'quick', got {quikc_guesses:?}"
        );
        assert!(quikc_guesses.len() <= MAX_GUESSES);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_spellchecker_handles_emoji_offset() {
        let mut checker = PlatformSpellChecker::new();
        let text = "😀 teh";
        let ranges = checker.check_text(text);
        let words: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(words, vec!["teh"], "got ranges={ranges:?} words={words:?}");
        assert_eq!(ranges, vec![5..8]);
    }
}
