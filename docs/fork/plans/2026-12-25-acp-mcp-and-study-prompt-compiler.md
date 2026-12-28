---
status: ready
issue: CAM-3628
epic: CAM-3627
base: origin/master
---

# Plan: Policy-filtered ACP `mcpServers` injection and 4-block Study prompt compiler

Give every ACP session launched by `astrolabe-relay` a validated, space-filtered `mcpServers` list on `session/new` and `session/load`, plus an optional deterministic four-block preamble compiled from a private operator config file (`<state dir>/acp-study.json`).

## Design

- **Private policy file (`<state dir>/acp-study.json`, max 64 KiB):** Loaded through `start_policy::read_private_file_strict` (regular file, `O_NOFOLLOW | O_NONBLOCK` + `fstat`, non-symlinked `euid`/root-owned non-group/other-writable ancestors, leaf owned by relay `euid`, mode `& 0o022 == 0`). Missing file yields empty defaults; any ownership, mode, size, JSON, or schema error fails closed to empty defaults and logs a sanitized reason.
- **MCP server validation & space gating (`study_acp.rs`):**
  - Unique `name` matching `1..=64` ASCII `[A-Za-z0-9_-]`.
  - Stdio transport: bare executable name (not `.`/`..`, no `/`, `\`, or control chars) or absolute regular executable under non-symlinked `euid`/root-owned ancestors opened with `O_NOFOLLOW | O_NONBLOCK` + `fstat` (not group/other-writable; execute-only binaries refused; residual load-to-exec TOCTOU remains inherent to path-based ACP `mcpServers`); refuses any `LD_*`/`DYLD_*` prefix plus shell and interpreter-startup `env` variables.
  - HTTP/SSE transport: `https://` or loopback `http://` (`127.0.0.1`, `localhost`, `[::1]`) only; rejects backslashes, embedded userinfo credentials, malformed IPv6/ports, control characters, and non-loopback plaintext `http://`; rejects header control characters other than tab.
  - `tier`: `"standard"` (default) or `"privileged"`. Any `"privileged"` server without a non-empty `allowed_spaces` fails config validation. A server with `allowed_spaces` is injected only when the session's `space` matches exactly. `initialize` and `session/new`/`session/load` stay pipelined unconditionally, relying on agent-side rejection if an agent does not advertise `mcpCapabilities.http`/`.sse`.
- **Deterministic 4-block prompt compiler (`BTreeMap` ordering):**
  1. `voice_core` (inline or private file, max 32 KiB)
  2. `room_charter` (`rooms[space]` else `default_charter`, max 16 KiB)
  3. `memory_index` (inline or private file, max 8 KiB and 120 lines)
  4. `model_shim` (exact or longest-prefix match against `model` then `preset`, max 512 bytes; whitespace-only shims skipped so fallback to `preset` works)
  - Emits `<study-context>` joining only non-empty blocks in strict `1 -> 2 -> 3 -> 4` order.
  - Prepended once on the very first `session/prompt` of a fresh session (`session/new`), never repeated on turn 2, never injected on `session/load`, and never written into `TrackedSession.topic`.
- **Unchanged boundaries:** `permission_mode` stays refused for ACP; `allow_once`-only fail-closed approval handling stays untouched.

## Checklist

- [x] Branch in isolated worktree from `origin/master` and persist plan
- [x] Push seed commit and open draft PR (`-R cameronsjo/astrolabe`)
- [x] Expose `read_private_file_capped` / `read_private_file_strict` and harden `check_private_executable` in `src/start_policy.rs`
- [x] Add `src/study_acp.rs` and export it in `src/lib.rs`
- [x] Add `session_new_request_with_mcp` and `session_load_request_with_mcp` in `src/acp.rs`
- [x] Wire spawn-time policy reload, filtered `mcpServers`, and single-shot turn-1 preamble into `src/runtime.rs` and `src/relay.rs`
- [x] Add unit and mock ACP subprocess E2E tests covering security refusals, space gating, `env`/`headers` serialization, and single-injection semantics
- [x] Document `<state dir>/acp-study.json` in `astrolabe/AGENTS.md`, `astrolabe/CHANGELOG.md`, and `docs/fork/CHANGES.md`
- [x] Run `cargo test --workspace --no-fail-fast`, `cargo build --workspace`, and `scripts/fork/seams`
- [x] Independent code & security review, fix findings, post review markers at HEAD, and flip draft PR to ready
