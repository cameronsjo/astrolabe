//! FORK(word-colors): whole-word orthographic splitting, ligature/soft-hyphen
//! offset mapping, and non-prose run filtering for rendered paragraph text.

use std::ops::Range;

/// How many non-plain runs a paragraph may pass to the tagger.
const ODD: usize = 600;
/// Longest unbroken run passed to the tagger, in UTF-16 units.
const MAX_RUN_U16: usize = 48;

const IN_NOUN_STOPLIST: &[&str] = &[
    "assassin", "basin", "begin", "bin", "bulletin", "cabin", "chin", "coffin", "cousin",
    "dolphin", "goblin", "grin", "heroin", "insulin", "latin", "margin", "muffin", "napkin",
    "origin", "penguin", "pin", "porcelain", "protein", "pumpkin", "raisin", "resin", "satin",
    "sin", "skin", "spin", "thin", "tin", "toxin", "twin", "urchin", "violin", "vitamin", "win",
    "within",
];

#[inline]
fn ligature(c: char) -> Option<&'static str> {
    match c {
        '\u{00AD}' => Some(""),
        'ﬀ' => Some("ff"),
        'ﬁ' => Some("fi"),
        'ﬂ' => Some("fl"),
        'ﬃ' => Some("ffi"),
        'ﬄ' => Some("ffl"),
        'ﬅ' | 'ﬆ' => Some("st"),
        _ => None,
    }
}

#[inline]
fn is_combining_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

#[inline]
fn is_entry_punct(c: char) -> bool {
    matches!(
        c,
        '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '“' | '”' | '‘' | '’' | '«' | '»' | '('
            | ')' | '[' | ']' | '-' | '\u{2010}'..='\u{2015}' | '…' | '/'
    )
}

#[inline]
fn is_plain(run: &str) -> bool {
    let b = run.as_bytes();
    if b.is_empty() {
        return false;
    }
    if b.iter().all(|x| x.is_ascii_digit()) {
        return true;
    }
    let last = b[b.len() - 1];
    let head = if matches!(last, b'.' | b',' | b';' | b':' | b'!' | b'?') && b.len() > 1 {
        &b[..b.len() - 1]
    } else {
        b
    };
    !head.is_empty() && head.iter().all(|x| x.is_ascii_alphabetic())
}

#[inline]
fn is_readable_run(run: &str) -> bool {
    let letters = run
        .chars()
        .all(|c| c.is_alphabetic() || is_combining_mark(c) || is_entry_punct(c));
    if letters {
        return true;
    }
    run.chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '$' | '€' | '£' | '%') || is_entry_punct(c))
}

/// Normalizes odd spaces, expands PDF ligatures / removes soft hyphens while
/// tracking original UTF-8 byte offsets, and masks non-prose runs (IDs, `%s`,
/// `CAM_12`, runs longer than 48 UTF-16 units, and non-plain runs past 600).
pub(super) fn readable(text: &str) -> (String, Vec<usize>) {
    let mut clean = String::with_capacity(text.len());
    let mut bmap = Vec::with_capacity(text.len() + 1);

    for (orig_b, ch) in text.char_indices() {
        if let Some(rep) = ligature(ch) {
            clean.push_str(rep);
            for _ in 0..rep.len() {
                bmap.push(orig_b);
            }
        } else if ch.is_whitespace() && !matches!(ch, ' ' | '\t' | '\r' | '\n') {
            clean.push(' ');
            bmap.push(orig_b);
        } else {
            clean.push(ch);
            for _ in 0..ch.len_utf8() {
                bmap.push(orig_b);
            }
        }
    }
    bmap.push(text.len());
    debug_assert_eq!(bmap.len(), clean.len() + 1);

    // Mask disallowed runs in place with spaces so `clean.len()` and `bmap` stay aligned.
    // SAFETY: only whole runs bounded by ASCII whitespace are overwritten, and every
    // replacement byte is ASCII `b' '`, keeping UTF-8 boundaries valid.
    let bytes = unsafe { clean.as_bytes_mut() };
    let mut odd = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        let run = std::str::from_utf8(&bytes[start..i]).unwrap_or("");
        let keep = run.encode_utf16().count() <= MAX_RUN_U16
            && (is_plain(run) || (is_readable_run(run) && {
                odd += 1;
                odd <= ODD
            }));
        if !keep {
            bytes[start..i].fill(b' ');
        }
    }

    (clean, bmap)
}

#[derive(Clone, Debug)]
pub(super) struct OrthWord {
    pub(super) text: String,
    pub(super) norm: String,
    pub(super) start_b: usize,
    pub(super) end_b: usize,
}

#[inline]
fn is_colloquial_in_apos(word: &str) -> bool {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 5 {
        return false;
    }
    let last = chars[chars.len() - 1];
    if last != '\'' && last != '’' {
        return false;
    }
    let stem: String = chars[..chars.len() - 1].iter().collect();
    let lower = stem.to_lowercase();
    if !lower.ends_with("in") || !stem.chars().all(|c| c.is_alphabetic()) {
        return false;
    }
    !IN_NOUN_STOPLIST.contains(&lower.as_str())
}

#[inline]
fn norm_of_orth(word: &str) -> String {
    let mut lower = if word.is_ascii() {
        word.to_ascii_lowercase()
    } else {
        word.to_lowercase()
            .chars()
            .map(|c| if c == '’' || c == '‘' { '\'' } else { c })
            .collect()
    };
    if is_colloquial_in_apos(word) {
        lower.pop();
        lower.push('g');
    }
    lower
}

#[inline]
fn is_leading_punct(c: char) -> bool {
    matches!(
        c,
        '(' | '[' | '{' | '"' | '\'' | '“' | '‘' | '«' | '`' | '$' | '£' | '€' | '¥' | '#' | '@'
            | '~' | '*' | '—' | '–'
    )
}

#[inline]
fn is_trailing_punct(c: char) -> bool {
    matches!(
        c,
        ')' | ']' | '}' | '"' | '\'' | '”' | '’' | '»' | '`' | '.' | ',' | ';' | ':' | '!' | '?'
            | '…' | '%' | '*' | '_' | '—' | '–'
    )
}

#[inline]
fn is_apos(c: char) -> bool {
    c == '\'' || c == '’'
}

#[inline]
fn is_word_sep(c: char) -> bool {
    matches!(c, '—' | '–' | '/' | '|' | '-' | '(' | ')')
}

/// Splits text into whole orthographic words without splitting internal apostrophes.
pub(super) fn split_orth_words(text: &str) -> Vec<OrthWord> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        let start_b = i;
        while i < bytes.len() {
            let c = text[i..].chars().next().unwrap();
            if c.is_whitespace() {
                break;
            }
            i += c.len_utf8();
        }
        let chunk = &text[start_b..i];
        let is_url = chunk.starts_with("http://")
            || chunk.starts_with("https://")
            || chunk.starts_with("www.");
        let is_cli_flag = chunk.starts_with("--")
            && chunk.len() > 2
            && chunk.as_bytes()[2].is_ascii_alphanumeric();

        let mut pre_end = 0usize;
        let mut suf_start = chunk.len();
        if !is_url {
            for (ci, c) in chunk.char_indices() {
                if is_cli_flag && c == '-' {
                    break;
                }
                if is_leading_punct(c) {
                    pre_end = ci + c.len_utf8();
                } else {
                    break;
                }
            }
            let tail = &chunk[pre_end..];
            let mut end_rel = tail.len();
            let keep_dot = matches!(
                tail.to_lowercase().as_str(),
                "mr." | "mrs." | "ms." | "dr." | "prof." | "sr." | "jr." | "st." | "vs."
                    | "etc." | "inc." | "ltd." | "corp." | "u.s." | "e.g." | "i.e."
            );
            let has_leading_single_quote =
                chunk[..pre_end].chars().any(|c| c == '\'' || c == '‘');
            while end_rel > 0 {
                let (ci, c) = tail[..end_rel].char_indices().next_back().unwrap();
                if c == '.' && keep_dot && end_rel == tail.len() {
                    break;
                }
                if is_apos(c)
                    && !has_leading_single_quote
                    && is_colloquial_in_apos(&tail[..end_rel])
                {
                    break;
                }
                if is_trailing_punct(c) {
                    end_rel = ci;
                } else {
                    break;
                }
            }
            suf_start = pre_end + end_rel;
        }

        let push_word = |out: &mut Vec<OrthWord>, rel_start: usize, rel_end: usize| {
            if rel_start >= rel_end {
                return;
            }
            let s = &chunk[rel_start..rel_end];
            out.push(OrthWord {
                text: s.to_string(),
                norm: norm_of_orth(s),
                start_b: start_b + rel_start,
                end_b: start_b + rel_end,
            });
        };

        let mut pc = 0usize;
        for c in chunk[..pre_end].chars() {
            let next = pc + c.len_utf8();
            push_word(&mut out, pc, next);
            pc = next;
        }

        if pre_end < suf_start {
            let mid = &chunk[pre_end..suf_start];
            let keep_whole = is_url || is_cli_flag || mid.contains('@');
            if keep_whole {
                push_word(&mut out, pre_end, suf_start);
            } else {
                let mut seg_start = pre_end;
                for (mi, c) in mid.char_indices() {
                    let abs_i = pre_end + mi;
                    if is_word_sep(c) {
                        if abs_i > seg_start {
                            push_word(&mut out, seg_start, abs_i);
                        }
                        push_word(&mut out, abs_i, abs_i + c.len_utf8());
                        seg_start = abs_i + c.len_utf8();
                    }
                }
                if seg_start < suf_start {
                    push_word(&mut out, seg_start, suf_start);
                }
            }
        }

        let mut tc = suf_start;
        for c in chunk[suf_start..].chars() {
            let next = tc + c.len_utf8();
            push_word(&mut out, tc, next);
            tc = next;
        }
    }
    out
}

/// Splits text into sentence-like segments preserving byte offsets.
pub(super) fn split_sentences_ranges(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut seg_start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            if i > seg_start && !text[seg_start..i].trim().is_empty() {
                out.push(seg_start..i);
            }
            seg_start = i + 1;
            i += 1;
            continue;
        }
        if matches!(b, b'.' | b'!' | b'?') && i + 1 < bytes.len() && bytes[i + 1] == b' ' {
            let word_end = i;
            let mut ws = word_end;
            while ws > seg_start && bytes[ws - 1].is_ascii_alphabetic() {
                ws -= 1;
            }
            let abbr = text[ws..word_end].to_ascii_lowercase();
            let is_abbr = matches!(
                abbr.as_str(),
                "mr" | "mrs" | "ms" | "dr" | "prof" | "sr" | "jr" | "st" | "vs" | "etc"
                    | "inc" | "ltd" | "corp" | "eg" | "ie"
            ) || (word_end - ws == 1 && b == b'.');
            if !is_abbr {
                let end = i + 1;
                if end > seg_start && !text[seg_start..end].trim().is_empty() {
                    out.push(seg_start..end);
                }
                seg_start = end;
            }
        }
        i += 1;
    }
    if seg_start < bytes.len() && !text[seg_start..].trim().is_empty() {
        out.push(seg_start..bytes.len());
    }
    out
}

/// True for code-like, symbol-only, filename, domain, or key=val words that stay plain.
#[inline]
pub(super) fn is_code_like_word(word: &str) -> bool {
    if !word.chars().any(|c| c.is_alphabetic()) {
        return true;
    }
    if word.starts_with("--") && word.len() > 2 && word.as_bytes()[2].is_ascii_alphanumeric() {
        return true;
    }
    if word.contains('_') && word.chars().any(|c| c.is_ascii_alphanumeric()) {
        return true;
    }
    if word.contains('=') || word.contains("://") {
        return true;
    }
    if let Some(dot) = word.rfind('.') {
        if dot > 0 && dot + 1 < word.len() {
            let ext = &word[dot + 1..];
            let lower = word.to_ascii_lowercase();
            let is_abbr = matches!(
                lower.as_str(),
                "u.s" | "e.g" | "i.e" | "a.m" | "p.m" | "mr" | "mrs" | "ms" | "dr"
            );
            if !is_abbr
                && (2..=6).contains(&ext.len())
                && ext.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                return true;
            }
        }
    }
    false
}
