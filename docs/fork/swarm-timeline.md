# Swarm Track: Timeline (CAM-3445)

Fork-only enhancements to the Astrolabe Timeline pane (`src/fork/session_timeline.rs`, `src/fork/session_timeline_view.rs`, `defaults/mods/astrolabe-timeline/`). No upstream-owned files or `Cargo.toml` / `Cargo.lock` / `defaults/herdr.d.ts` files were modified.

## Summary of Changes

1. **Multi-harness discovery & parsing (`src/fork/session_timeline.rs`)**
   - Preserved `transcript_from_label` for backward compatibility (Claude Code `.../projects/<folder>/<uuid>.jsonl` only).
   - Added `SourceKind { ClaudeCode, Pi, Antigravity, Codex, Relay }` and `resolve_source(spec: &str)` / `resolve_source_with_roots(spec, &SourceRoots)`:
     - Claude Code: `.../projects/<folder>/<uuid>.jsonl`
     - Pi: `.../.pi/agent/sessions/<folder>/<ts>_<uuid>.jsonl` (or `<uuid>.jsonl`)
     - Antigravity: `.../antigravity-cli/brain/<uuid>/.system_generated/logs/transcript.jsonl` and `agy:<uuid>` (strips `<USER_REQUEST>` wrapper and `<ADDITIONAL_METADATA>`)
     - Codex: `.../.codex/sessions/YYYY/MM/DD/rollout-*.jsonl` (handles `session_meta`, `turn_context`, `event_msg`, `response_item`, `apply_patch`, deduping matching `event_msg` + `response_item` user prompts)
     - Astrolabe Relay: `relay:<session_id>` (1–64 `[A-Za-z0-9_-]`, rejects `unattributed`; follows `sessions.json` `sessionFile` / `harnessSessionId` when valid and regular, else filters `<state_dir>/events.jsonl` by `sessionId`)
     - Bounded discovery: `auto:<harness>:<cwd>` (scans only that harness's standard root, capped entries and peek bytes, regular files only, rejects `..`)
   - Kept `O_NONBLOCK` regular-file opening, `POLL_BYTES` incremental streaming, `LINE_BYTES` line cap, `clean()` / `clean_multiline()` control and bidi stripping, and `https://`-only links.

2. **Rich facts & per-Ask turn outcomes (`src/fork/session_timeline.rs`)**
   - `Facts`: added `harness: Option<SourceKind>`, `model: Option<String>`, `commits: usize`, `files_touched: usize`.
   - `Ask`: added `full_text` (max 4,000 chars), `reply_summary` (max 240 chars), `commits: Vec<CommitRef>` (parsed from `[branch sha] subject`), `files_touched: Vec<String>` (deduped basenames, max 16), `tool_calls: usize`, `errors: usize`, `duration_ms: Option<i64>`.
   - Added `context_label(branch, cwd)` (never shows bare `"HEAD"` — falls back to `cwd` basename), `short_model(model)`, `format_duration(ms)`, `auto_session_key(kind, cwd)` (dual 32-bit FNV-1a shared with JS), and `build_digest(timeline, max_bytes)` (<= 48 KB UTF-8 sanitized recap digest).

3. **Interactive timeline view (`src/fork/session_timeline_view.rs`)**
   - Kept `SessionTimeline` component surface strictly `since(atMs)` (respecting `astrolabe_card` catalog test) and kept `RecapHead` intact.
   - Kept all text sizes and corner radii on `tokens::text::*` / `tokens::radius::*` (respecting `src/fork/tokens.rs`).
   - Added harness badge, shortened model, context label (never bare `"HEAD"`), commit count, and file count to the facts bar.
   - Added `expanded: HashSet<usize>` and `filter: Filter` (`All`, `Human`, `Output`, `Errors`); filter pills appear when `entries.len() > 3`.
   - Collapsed `Ask` rows show up to 2 lines plus muted outcome subtitle (`N files · N commits · 4m` / `reply_summary` preview) and clickable `https://` chips.
   - Expanded `Ask` rows show `full_text`, `reply_summary`, touched file basenames (`MONO`), commit SHAs + subjects, clickable `https://` chips, and a `Copy` button using `ClipboardItem::new_string`.
   - For non-Claude and `auto:` sources, writes `<app_dir>/astrolabe/recaps/<session_key>.digest.txt` atomically (`0o600` on Unix) so the mod never reads raw transcripts.

4. **Mod wiring & multi-harness recap (`defaults/mods/astrolabe-timeline/timeline.js`, `main.js`)**
   - `sourceOf` resolves in order: `props.session`, `transcript_path` label, `astrolabe.session` label, `agy-id` label, `auto:<harness>:<cwd>`.
   - Empty-state blocker copy names all 5 harnesses and retains the Claude Code status-line hint.
   - Preserves `--fork-session` for Claude Code transcripts; pipes the bounded sanitized digest (`digestFile`) via `exec` `stdin` option to tool-less `claude -p --no-session-persistence --tools "" --strict-mcp-config --disallowedTools "mcp__*" -- <prompt>` for non-Claude and `auto:` sources.
   - Keeps `scripts/fork-mods.test.ts` green without modifying it (3 `readTextFile` calls, 1 `exec` call with `timeout: RECAP_TIMEOUT`, no `watchFolder` or `fs/promises`).

## Verification

- Local JS/seam checks run: `bun test scripts/fork/astrolabe-timeline-harnesses.test.ts`, `bun test scripts/fork-mods.test.ts`, `bun run test:scripts`, `bash scripts/fork/seams`.
- Remote Rust/Cargo build and tests required on a remote build host (not run locally per environment rules).
