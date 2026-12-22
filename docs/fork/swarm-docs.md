# Swarm Track: Docs (`astrolabe-doc` EPUB Reader, PDF Handoff, `CAM-3428`)

100% mod-first changes inside `defaults/mods/astrolabe-doc/` with zero Rust edits.

## What Changed

### 1. Native EPUB Reader (`defaults/mods/astrolabe-doc/epub.js`, `doc.js`, `link.js`, `main.js`)
- Recognized `.epub` and `.pdf` alongside `.md`/`.markdown` in `doc.js` (`linkTarget`, `recentDocs`), `link.js` (`handleLink`), and `main.js` (`pick`, `load`, `show`, `preview`, `header`).
- Added `defaults/mods/astrolabe-doc/epub.js` with pure helpers (`isEpub`, `isPdf`, `encodeFileUrl`, `epubChapterTarget`, `parseEpubMeta`, `epubCommentPrefix`, `createChapterCache`) and an embedded hardened Python 3 stdlib extractor (`EPUB_PY`).
- Invoked `EPUB_PY` via `exec("python3", ["-I", "-c", EPUB_PY, file, mode, ...], { on: this.on, timeout: 15000 })`:
  - Rejects symlinks and non-regular files (`os.lstat`, `S_ISLNK`, `S_ISREG`, `O_NOFOLLOW`, `os.fstat`).
  - Bounds archives at 100 MB, individual members at 4 MB uncompressed, and total scanned XML/content at 32 MB (both declared headers and streamed reads).
  - Rejects member names with control chars, absolute/drive prefixes, or `..` segments; rejects backslashes and traversal in internal OPF/chapter hrefs (raising `ValueError` for link-path validation so bad `<a href="/abs.xhtml">` links are silently dropped with no stderr noise on exit 0, while fatal archive/OPF errors still call `fail()`).
  - Rejects `<!ENTITY` declarations (UTF-8, UTF-16, UTF-32) before XML parsing.
  - Resolves `META-INF/container.xml` -> OPF metadata (`dc:title`, `dc:creator`), manifest, spine -> EPUB3 `<nav epub:type="toc">` or EPUB2 NCX `<navMap>`, falling back to first heading, HTML `<title>`, or filename stem.
  - Converts XHTML to sanitized GFM Markdown (headings, paragraphs, bold/italic/del/code/pre, blockquotes including inline-start blocks, nested lists, tables, `<hr>`, internal links rewritten to `epub-chapter:<index>#<anchor>`). Strips `<script>`, `<style>`, `<svg>`, `<iframe>`, `<object>`, `<embed>`, `<noscript>`, `<template>`, `<math>`, and all `<img>` tags (external and `data:`).
  - Strips control bytes (`\x00-\x08\x0b-\x1f\x7f-\x9f`), C1, bidi overrides, zero-width/invisible marks, and Unicode tag characters (`U+E0000-U+E007F`) via `clean_text()` across body text, `<pre>`/`<code>` buffers, list items, links, and final Markdown output (preserving `\n` and `\t` where appropriate). Percent-encodes `\r`, `\n`, `\t`, whitespace, control chars, and `< > ( )` in `http(s)` URLs and escapes `[` and `]` in anchor labels so link text cannot spoof Markdown syntax.
- Updated `main.js`:
  - Read-only mode for EPUB and PDF (Edit/Split hidden and blocked; `raw_html(false)` and `!\u2060[` neutralization; word joiners stripped in `send()` and `copySource()`).
  - Left rail shows book title, creator, clickable chapter list (current chapter highlighted), and within-chapter heading outline, all sanitized via `clean()`.
  - Chapter bar (`‹ Prev` · `Chapter N / M: <Title>` · `Next ›`), 16-entry LRU chapter cache with next-chapter background preload, `localStorage` chapter persistence, in-place `epub-chapter:` navigation, and `"Comment on <path> (Chapter N — <Title>):"` comment prefix. Validates parsed chapter JSON is a non-null plain object (not an array or primitive) before reading fields, resetting `epubLoading` on invalid payloads.
  - Skipped repo-wide markdown backlink `grep` when viewing `.epub` or `.pdf`.

### 2. PDF Browser Handoff & Text Fallback (`epub.js`, `doc.js`, `link.js`, `main.js`)
- Added `encodeFileUrl(absPath)` to produce RFC 8089 `file:///...` URLs (percent-encoding spaces, `#`, `?`, `%`, unicode, and reserved characters; rejecting relative paths, `..`, control bytes, and lone UTF-16 surrogates without throwing).
- Local `.pdf` (`!this.on`): resolves `realpath` and calls `openBrowser(encodeFileUrl(realPath))` (async `run("browser.open", { url, place: "right" })` wrapper). Because `run("browser.open")` in `src/mods.rs` returns `null` synchronously upon queueing `Request::Run` (with no URL error propagation back to JS), `astrolabe-doc` treats `null`/`undefined` as an unconfirmed dispatch (`pdfDispatched = true`, `pdfOpened = false`), never claims PDFKit confirmed opening, and automatically extracts the inline `pdftotext` preview while still opening the Browser pane when local PDF support is present. Only an explicit `true` or `{ ok: true }` (with no error) marks `pdfOpened = true`. On explicit refusal, error return, throw, or rejection, `pdfOpened` and `pdfDispatched` stay `false`, the error is surfaced with plain user-facing copy, and the pane degrades cleanly to `extractPdfText` while keeping **Reopen in Browser** and **Extract text here** available. `reopenPdfInBrowser` returning `null` does not bump `reads` or cancel an in-flight `extractPdfText`.
- Remote SSH `.pdf` (`this.on`), refused Browser handoff, or **Extract text here**: invokes `exec("pdftotext", ["-layout", "-nopgbrk", "--", target, "-"], { on: this.on, timeout: 15000 })` (path after `--`, never shell-interpolated), sanitizes output with `clean()` (preserving `\n`/`\t`), rejects NUL-containing binary output, and shows clear fallback messages for missing `pdftotext`, non-zero exit, or scanned/empty PDFs.

### 3. `CAM-3428` Fixes (`main.js`, `doc.js`)
- `main.js` `load()` now saves any active non-read status (such as `"Not saved"` or `"Not sent"`) in `this.coveredStatus` when a failed read temporarily displays a read-error banner while `this.dirty`, and restores it when the next read succeeds (without clobbering any newer status written in the meantime). Cleared `readStatus` and `coveredStatus` alongside `status` in `save()` and the `findJournal` follow path.
- `doc.js` `journalsOf(transcript, home)` rejects control, C1, `\u2028`/`\u2029`, bidi, invisible/zero-width marks, and Unicode tag chars (`U+E0000-U+E007F`) in `transcript` before parsing (preserving leading spaces and one trailing LF), returning `[]`, matching `clean()`.

## Tests
- Added `scripts/fork/astrolabe-doc-epub.test.ts` covering real EPUB2/EPUB3/fallback zip archives, XHTML-to-Markdown conversion and stripping, self-closing anchors and self-closing `<script/>` tags, security rejections (traversal, absolute, control names, UTF-8/UTF-16 XXE, oversized member, sparse >100 MB archive, symlink, directory), link URL control/whitespace percent-encoding, anchor bracket escaping, control/bidi/tag-char stripping in EPUB and `pdftotext` output, silent drop of bad internal links without stderr noise, non-object chapter JSON handling, `encodeFileUrl` (including lone UTF-16 surrogates)/routing/cache/metadata helpers, `Doc` runtime EPUB/PDF flows (including real-host `null` unconfirmed dispatch with auto-extraction, `reopenPdfInBrowser` returning `null` without cancelling in-flight extraction, explicit confirmed success, throw, rejection, and error-return fallback paths), and both `CAM-3428` regressions.

## Divergence / Maintenance Notes
- Zero Rust files touched (`remote_build_needed: false`).
- `run("browser.open")` returns `null` synchronously upon queueing `Request::Run` (with no URL error propagation back to JS); `astrolabe-doc` treats `null` as unconfirmed dispatch and extracts the inline `pdftotext` preview automatically while also opening the Browser pane when local PDF support is present.
- `defaults/mods/astrolabe-doc/doc.js` keeps zero `import` statements (using re-export only) to satisfy the module-boundary test in `scripts/fork-mods.test.ts`.
