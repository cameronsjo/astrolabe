//! FORK(astrolabe-session): Monotonic stable-prefix Markdown chunker.
//!
//! Splits streaming assistant Markdown into:
//! - `completed`: immutable top-level chunks (paragraphs, closed fenced code
//!   blocks, completed lists) each tagged with a fast content hash so GPUI
//!   `TextViewState` entities can be memoized and never re-parsed during
//!   subsequent token deltas.
//! - `streaming`: the trailing active chunk currently receiving deltas.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownChunk {
    pub index: usize,
    pub hash: u64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkdownChunks {
    pub completed: Vec<MarkdownChunk>,
    pub streaming: String,
}

/// Incremental line-level scanner state for streaming Markdown into `MarkdownChunks`.
/// Keeps per-token streaming O(delta) instead of O(active_chunk_len²) on long code fences
/// or paragraphs, while preserving exact parity with [`split_markdown_chunks`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IncrementalMarkdownScanner {
    chunk_start: usize,
    scan_pos: usize,
    active_fence: Option<(char, usize)>,
    has_content: bool,
}

impl IncrementalMarkdownScanner {
    /// Advances `chunks` after `delta` has been appended to `text`.
    pub fn push_delta(&mut self, text: &str, delta: &str, chunks: &mut MarkdownChunks) {
        if delta.is_empty() {
            return;
        }
        // Fast path: when `delta` contains no newline and cannot open a fence on the current
        // incomplete line, no chunk boundary can close. Append in-place in O(delta).
        if !delta.as_bytes().contains(&b'\n') {
            let line = &text[self.scan_pos..];
            let may_open_fence = self.active_fence.is_none()
                && self.has_content
                && self.scan_pos > self.chunk_start
                && line.trim_start_matches(' ').starts_with(['`', '~']);
            if !may_open_fence {
                chunks.streaming.push_str(delta);
                return;
            }
        }

        let prev_chunk_start = self.chunk_start;
        let bytes = text.as_bytes();

        while self.scan_pos < bytes.len() {
            let line_start = self.scan_pos;
            let newline_rel = bytes[line_start..].iter().position(|&b| b == b'\n');
            let (line, next_pos, has_newline) = match newline_rel {
                Some(rel) => (&text[line_start..line_start + rel], line_start + rel + 1, true),
                None => (&text[line_start..], bytes.len(), false),
            };
            let line_no_cr = line.strip_suffix('\r').unwrap_or(line);

            if let Some((f_char, f_len)) = self.active_fence {
                if !has_newline {
                    break;
                }
                if let Some((c, len, rest)) = parse_fence(line_no_cr)
                    && c == f_char
                    && len >= f_len
                    && rest.trim().is_empty()
                {
                    self.active_fence = None;
                    let slice = text[self.chunk_start..next_pos].trim_end_matches(['\r', '\n']);
                    if !slice.trim().is_empty() {
                        let idx = chunks.completed.len();
                        chunks.completed.push(MarkdownChunk {
                            index: idx,
                            hash: hash_chunk(slice),
                            text: slice.to_owned(),
                        });
                    }
                    self.chunk_start = next_pos;
                    self.has_content = false;
                }
                self.scan_pos = next_pos;
                continue;
            }

            // Not inside a fence.
            if let Some((c, len, rest)) = parse_fence(line_no_cr)
                && (c != '`' || !rest.contains('`'))
            {
                if self.has_content && line_start > self.chunk_start {
                    let slice = text[self.chunk_start..line_start].trim_end_matches(['\r', '\n']);
                    if !slice.trim().is_empty() {
                        let idx = chunks.completed.len();
                        chunks.completed.push(MarkdownChunk {
                            index: idx,
                            hash: hash_chunk(slice),
                            text: slice.to_owned(),
                        });
                    }
                    self.chunk_start = line_start;
                }
                if !has_newline {
                    break;
                }
                self.active_fence = Some((c, len));
                self.has_content = true;
                self.scan_pos = next_pos;
                continue;
            }

            if !has_newline {
                break;
            }

            if line_no_cr.trim().is_empty() {
                if self.has_content {
                    let slice = text[self.chunk_start..line_start].trim_end_matches(['\r', '\n']);
                    if !slice.trim().is_empty() {
                        let idx = chunks.completed.len();
                        chunks.completed.push(MarkdownChunk {
                            index: idx,
                            hash: hash_chunk(slice),
                            text: slice.to_owned(),
                        });
                    }
                    self.chunk_start = next_pos;
                    self.has_content = false;
                } else {
                    self.chunk_start = next_pos;
                }
            } else {
                self.has_content = true;
            }

            self.scan_pos = next_pos;
        }

        if self.chunk_start != prev_chunk_start {
            chunks.streaming = text[self.chunk_start..].to_owned();
        } else {
            chunks.streaming.push_str(delta);
        }
    }
}

/// Fast non-cryptographic content hash for memoizing completed Markdown chunks.
pub(super) fn hash_chunk(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// Detects an opening or closing Markdown fence (3+ backticks or tildes with
/// up to 3 leading spaces). Returns `(fence_char, fence_len, rest_of_line)`.
fn parse_fence(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.strip_prefix("   ").or_else(|| line.strip_prefix("  ")).or_else(|| line.strip_prefix(' ')).unwrap_or(line);
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == first as u8).count();
    if count < 3 {
        return None;
    }
    Some((first, count, &trimmed[count..]))
}

/// Splits `text` into stable completed chunks and a trailing streaming buffer.
///
/// Monotonicity invariant: once a chunk boundary is closed (blank line outside
/// a fenced code block, or closing fence followed by a newline), appending more
/// characters to `text` never alters any earlier chunk's `text` or `hash`.
pub fn split_markdown_chunks(text: &str) -> MarkdownChunks {
    if text.is_empty() {
        return MarkdownChunks::default();
    }

    let mut completed = Vec::new();
    let mut chunk_start = 0usize;
    let mut active_fence: Option<(char, usize)> = None;
    let mut has_content = false;

    let bytes = text.as_bytes();
    let mut pos = 0usize;

    while pos < bytes.len() {
        let line_start = pos;
        let newline_rel = bytes[pos..].iter().position(|&b| b == b'\n');
        let (line, next_pos, has_newline) = match newline_rel {
            Some(rel) => (&text[line_start..line_start + rel], line_start + rel + 1, true),
            None => (&text[line_start..], bytes.len(), false),
        };
        let line_no_cr = line.strip_suffix('\r').unwrap_or(line);

        if let Some((f_char, f_len)) = active_fence {
            if has_newline {
                if let Some((c, len, rest)) = parse_fence(line_no_cr) {
                    if c == f_char && len >= f_len && rest.trim().is_empty() {
                        active_fence = None;
                        // Close the fenced block chunk right after its closing newline.
                        let slice = text[chunk_start..next_pos].trim_end_matches(['\r', '\n']);
                        if !slice.trim().is_empty() {
                            let idx = completed.len();
                            completed.push(MarkdownChunk {
                                index: idx,
                                hash: hash_chunk(slice),
                                text: slice.to_owned(),
                            });
                        }
                        chunk_start = next_pos;
                        has_content = false;
                    }
                }
            }
            pos = next_pos;
            continue;
        }

        // Not inside a fence.
        if let Some((c, len, rest)) = parse_fence(line_no_cr) {
            // Backtick info strings cannot contain backticks per CommonMark.
            if c != '`' || !rest.contains('`') {
                // Flush any preceding paragraph before the fence starts.
                if has_content && line_start > chunk_start {
                    let slice = text[chunk_start..line_start].trim_end_matches(['\r', '\n']);
                    if !slice.trim().is_empty() {
                        let idx = completed.len();
                        completed.push(MarkdownChunk {
                            index: idx,
                            hash: hash_chunk(slice),
                            text: slice.to_owned(),
                        });
                    }
                    chunk_start = line_start;
                }
                active_fence = Some((c, len));
                has_content = true;
                pos = next_pos;
                continue;
            }
        }

        if line_no_cr.trim().is_empty() {
            if has_content && has_newline {
                let slice = text[chunk_start..line_start].trim_end_matches(['\r', '\n']);
                if !slice.trim().is_empty() {
                    let idx = completed.len();
                    completed.push(MarkdownChunk {
                        index: idx,
                        hash: hash_chunk(slice),
                        text: slice.to_owned(),
                    });
                }
                chunk_start = next_pos;
                has_content = false;
            } else if !has_content && has_newline {
                chunk_start = next_pos;
            }
        } else {
            has_content = true;
        }

        pos = next_pos;
    }

    let streaming = text[chunk_start..].to_owned();
    MarkdownChunks { completed, streaming }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraphs_freeze_monotonically_with_stable_hashes() {
        let step1 = "First paragraph.\n\nSecond";
        let c1 = split_markdown_chunks(step1);
        assert_eq!(c1.completed.len(), 1);
        assert_eq!(c1.completed[0].text, "First paragraph.");
        assert_eq!(c1.streaming, "Second");

        let step2 = "First paragraph.\n\nSecond paragraph.\n\nThird";
        let c2 = split_markdown_chunks(step2);
        assert_eq!(c2.completed.len(), 2);
        assert_eq!(c2.completed[0], c1.completed[0], "earlier chunk must keep exact text and hash");
        assert_eq!(c2.completed[1].text, "Second paragraph.");
        assert_eq!(c2.streaming, "Third");
    }

    #[test]
    fn incremental_scanner_matches_full_split_across_small_deltas() {
        let full = "Intro paragraph.\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n\nTrailing para";
        let mut buf = String::new();
        let mut scanner = IncrementalMarkdownScanner::default();
        let mut chunks = MarkdownChunks::default();
        for piece in full.as_bytes().chunks(3) {
            let delta = std::str::from_utf8(piece).unwrap();
            buf.push_str(delta);
            scanner.push_delta(&buf, delta, &mut chunks);
            assert_eq!(chunks, split_markdown_chunks(&buf), "mismatch at prefix: {buf:?}");
        }
        assert_eq!(chunks, split_markdown_chunks(full));
    }

    #[test]
    fn fenced_code_blocks_stay_in_streaming_until_closing_fence_newline() {
        let open = "Intro\n\n```rust\nfn main() {\n\n    println!(\"hi\");\n}";
        let c_open = split_markdown_chunks(open);
        assert_eq!(c_open.completed.len(), 1);
        assert_eq!(c_open.completed[0].text, "Intro");
        assert!(c_open.streaming.starts_with("```rust\n"));

        let closed = format!("{open}\n```\nAfter");
        let c_closed = split_markdown_chunks(&closed);
        assert_eq!(c_closed.completed.len(), 2);
        assert_eq!(c_closed.completed[0], c_open.completed[0]);
        assert!(c_closed.completed[1].text.starts_with("```rust\n"));
        assert!(c_closed.completed[1].text.ends_with("```"));
        assert_eq!(c_closed.streaming, "After");
    }

    #[test]
    fn tilde_fences_and_lists_split_cleanly() {
        let text = "- item 1\n- item 2\n\n~~~sh\necho hi\n~~~\n\nTail";
        let chunks = split_markdown_chunks(text);
        assert_eq!(chunks.completed.len(), 2);
        assert_eq!(chunks.completed[0].text, "- item 1\n- item 2");
        assert_eq!(chunks.completed[1].text, "~~~sh\necho hi\n~~~");
        assert_eq!(chunks.streaming, "Tail");
    }
}
