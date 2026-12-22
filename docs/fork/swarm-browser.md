# Swarm Track: Browser

Summary of fork changes delivered on `cam-3441-featbrowser-webkit-kvocdp-efficiencies-local-pdf`.

## 1. CEF Main-Frame Navigation & Popup Origin Gate

- Added `HerdrRequest` (`wrap_request_handler!`, `on_before_browse`) in `src/browser/runtime.rs` and wired `request_handler()` on `HerdrClient`. Disallowed main-frame navigations are cancelled (`return 1`) and logged via `agent::loggable`.
- Added pure helper `agent::main_frame_nav_allowed` in `src/browser/agent.rs` so default and `browser-webkit` test suites cover the gate without the CEF framework.
- Hardened `agent::popup_allowed` via `agent::parse_comparable_origin` / `agent::same_popup_origin`: only `http` and `https` origins (including a single lowercase `blob:` unwrap) produce comparable `(scheme, host, port)` tuples, normalizing default ports (`80` / `443`) and handling IPv6 literals. Empty URLs, opaque origins (`about:blank`, `data:`, `file:`, `javascript:`, `mailto:`, nested `blob:`), missing hosts, control/whitespace characters, and malformed ports never compare equal as same-site.

## 2. Person-Only Single-File Local PDF Viewer

- Kept `agent::allowed_url` strictly unchanged (`http`, `https`, `about:blank` only).
- Added `src/browser/pdf.rs` (wired in `src/browser/mod.rs`) with strict `file:///...` parsing (empty host only, rejects query/fragment/backslash/control/encoded NUL or separators, UTF-8 decoding, rejects `.` and `..` after decoding, `.pdf` case-insensitive extension, `symlink_metadata` regular file only, Unix `O_NONBLOCK | O_NOFOLLOW` open, verifies `b"%PDF-"` magic bytes).
- Allowed local PDFs only on person-profile (`!agent_profile`) `WKWebView` panes initiated from `browser.open` / `browser.navigate` (never agent profile, never CDP `Page.navigate`, never popups, never web-initiated links/redirects).
- Loaded verified PDFs via `WKWebView::loadFileURL_allowingReadAccessToURL(&file_url, &file_url)`, passing the single PDF file URL as both arguments.
- Tracked `allowed_local_pdf: Option<PathBuf>` on `Wk` in `src/browser/webkit.rs`, cleared on `http(s)` / `about:blank` navigation and commit, and refused `agent_access` (`set_agent_access`, `ask`, `attach`) while a pane holds a local PDF.
- Added `engine::has_local_pdf` (`false` in `runtime.rs`).

## 3. Session Persistence & Provider-Epoch Restart Resilience

- Added `src/browser/persist.rs` (wired in `src/browser/mod.rs`) for owner-only (`0600`) atomic temp-file-and-rename persistence under `<app_home>/browser/`:
  - `session-state.json`: debounced per-browser live `url`, `zoom`, and `profile` validated through `agent::allowed_url` (plus `pdf::local_pdf_path` on person profile only; never `file:` on agent profile).
  - `provider-epoch.json`: `{ "pid", "started_at_ms", "active_agent_browsers" }`.
- Wired `Browsers` in `src/browser/native.rs` (with stubs in `src/browser/off.rs`) to load persisted state on startup, prefer persisted URL and zoom over stale `props.url` on restore, mirror restored URLs back to the tab document in `src/window/fork_browser.rs`, flush debounced updates (plus flush on `Drop`), and write `provider-epoch.json` on lifecycle/access/attach changes.
- Added `proxy::active_agent_browsers` and `proxy::check_provider_epoch` in `src/browser/proxy.rs`, returning actionable restart/reattach errors when an agent handle or caller epoch predates the current process.

## 4. Hot-Path Efficiencies & Inline Find-Bar Polish

- Added `webkit_helpers::KvoCoalescer` in `src/browser/webkit_helpers.rs` and wired `schedule_refresh` / `flush_pending_refreshes` in `src/browser/webkit.rs` so bursts of KVO `OBSERVED` property changes (`title`, `URL`, `loading`, `canGoBack`, `canGoForward`) collapse into one `Event::Page` update per browser per main-run-loop tick.
- Cached `MARKDOWN_WORLD` (`herdr-markdown`) alongside `WORLD` (`herdr-cdp`) on `State` in `src/browser/webkit.rs`.
- Added pure inline find-bar helpers (`FindBarKey`, `classify_find_bar_key`, `find_bar_command_args`, `FindBarState`) in `src/window/fork_browser.rs` with unit tests, and polished `Escape` dismissal (restores prior focus even when no browser page holds the keyboard) and `Enter` / `Shift+Enter` navigation (including when focus is on find-bar buttons).

## Verification Notes

- Local JS tests (`scripts/fork/browser-dev-run.test.ts`, `scripts/fork/browser-daily-pages.test.ts`, `scripts/fork/browser-daily-running.test.ts`) and `bash scripts/fork/seams` run locally; `scripts/fork/browser-markdown.test.ts` requires `happy-dom` (not installed in the worktree).
- Rust builds and unit tests (`cargo test` for default and `browser-webkit` features, plus `browser` check) are deferred to the remote macOS builders.
