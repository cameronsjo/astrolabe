---
status: in-progress
issue: CAM-3628
epic: CAM-3627
base: origin/master
---

# Plan: Policy-filtered ACP `mcpServers` injection and 4-block Study prompt compiler

Give every ACP session launched by `astrolabe-relay` a validated, space-filtered `mcpServers` list on `session/new` and `session/load`, plus an optional deterministic four-block preamble compiled from a private operator config file (`<state dir>/acp-study.json`).

## Design

- **Private policy file (`<state dir>/acp-study.json`, max 64 KiB):** Loaded through `start_policy::read_private_file_capped` (regular file, no symlink, owned by relay `euid`, mode `& 0o022 == 0`). Missing file yields empty defaults; any ownership, mode, size, JSON, or schema error fails closed to empty defaults and logs a sanitized reason.
- **MCP server validation & space gating (`study_acp.rs`):**
  - Unique `name` matching `1..=64` ASCII `[A-Za-z0-9_-]`.
  - Stdio transport: bare executable name (no `/`, `\`, `\0`) or absolute regular executable whose resolved path and parent directory are owned by `euid` or root and not group/other-writable; rejects dangerous loader/shell `env` variables (`LD_PRELOAD`, `LD_LIBRARY_PATH`, `DYLD_INSERT_LIBRARIES`, `DYLD_LIBRARY_PATH`, `DYLD_FRAMEWORK_PATH`, `BASH_ENV`, `ENV`, `ZDOTDIR`, `PATH`).
  - HTTP/SSE transport: `https://` or loopback `http://` (`127.0.0.1`, `localhost`, `[::1]`) only; rejects embedded userinfo credentials, control characters, and non-loopback plaintext `http://`.
  - `tier`: `"standard"` (default) or `"privileged"`. Any `"privileged"` server without a non-empty `allowed_spaces` fails config validation. A server with `allowed_spaces` is injected only when the session's `space` matches exactly.
- **Deterministic 4-block prompt compiler (`BTreeMap` ordering):**
  1. `voice_core` (inline or private file, max 32 KiB)
  2. `room_charter` (`rooms[space]` else `default_charter`, max 16 KiB)
  3. `memory_index` (inline or private file, max 8 KiB and 120 lines)
  4. `model_shim` (exact or longest-prefix match against `model` then `preset`, max 512 bytes)
  - Emits `<study-context>` joining only non-empty blocks in strict `1 -> 2 -> 3 -> 4` order.
  - Prepended once on the very first `session/prompt` of a fresh session (`session/new`), never repeated on turn 2, never injected on `session/load`, and never written into `TrackedSession.topic`.
- **Unchanged boundaries:** `permission_mode` stays refused for ACP; `allow_once`-only fail-closed approval handling stays untouched.

## Checklist

- [x] Branch in isolated worktree from `origin/master` and persist plan
- [ ] Push seed commit and open draft PR (`-R cameronsjo/astrolabe`)
- [ ] Expose `read_private_file_capped` in `src/start_policy.rs`
- [ ] Add `src/study_acp.rs` and export it in `src/lib.rs`
- [ ] Add `session_new_request_with_mcp` and `session_load_request_with_mcp` in `src/acp.rs`
- [ ] Wire spawn-time policy reload, filtered `mcpServers`, and single-shot turn-1 preamble into `src/runtime.rs` and `src/relay.rs`
- [ ] Add unit and mock ACP subprocess E2E tests covering security refusals, space gating, and single-injection semantics
- [ ] Document `<state dir>/acp-study.json` in `astrolabe/AGENTS.md` and `docs/fork/CHANGES.md`
- [ ] Run `cargo test --workspace --no-fail-fast`, `cargo build --workspace`, and `scripts/fork/seams`
- [ ] Independent code & security review, fix findings, post review marker at HEAD, and flip draft PR to ready
