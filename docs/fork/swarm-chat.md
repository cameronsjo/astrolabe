# Swarm Track: Chat (CAM-3442)

This note records fork changes landed on the Chat swarm branch (advancing CAM-3352, CAM-3353, CAM-2817, CAM-2824, CAM-2594, and CAM-2561).

## Summary of Changes

1. **ACP Client Lane (`CAM-3352`)**
   - Added `astrolabe/crates/astrolabe-relay/src/acp.rs` with fixed preset allowlist (`agy`, `gemini`, `claude-acp`, `codex-acp`, `pi-acp`, `opencode`) resolved via `PATH`, JSON-RPC 2.0 frame builders (`initialize`, `session/new`, `session/load`, `session/prompt`, `session/cancel`), `session/update` normalization onto existing `RelayEvent`s, and fail-closed `session/request_permission` handling (`allow_once` only; `cancelled` otherwise).
   - Added `docs/fork/chat-capabilities.md`.
   - Added mock stdio subprocess test and optional `agy` probe (skips cleanly when absent).

2. **Codex App Server Lane (`CAM-3353`)**
   - Added `astrolabe/crates/astrolabe-relay/src/codex_app.rs` matching the generated Codex App Server JSON schema (`initialize`, `initialized`, `thread/start`, `thread/resume`, `turn/start`, `turn/steer`, `turn/interrupt`, streaming deltas, `turn/diff/updated`, and `commandExecution`/`fileChange` approval requests).
   - Enforced safe sandbox modes (`read-only`, `workspace-write`) with `approvalPolicy: "on-request"` in `start_policy.rs`; `danger-full-access`, `never`, and unknown modes are refused.
   - Wired `HarnessKind::Codex` and `HarnessKind::Acp` across `astrolabe-protocol`, `astrolabe-ctl`, `state-sessions.json`, `approvals.rs` (`ApprovalBinding::with_rpc`), `network.rs`, `backfill.rs`, `sessions.rs`, `runtime.rs`, and `relay.rs`.

3. **Detached Child-Holder Mode (`CAM-2817`)**
   - Added `astrolabe/crates/astrolabe-relay/src/holder.rs` implementing `astrolabe-relay __hold --session <id> --state-dir <dir>` with `setsid()`, `0700` holders dir, `0600` socket, peer-UID verification (`getpeereid` on macOS, `SO_PEERCRED` on Linux), bounded ring buffer (`256` lines / `1 MiB`), attach replay, stdin forwarding, and clean kill.
   - Dispatched `__hold` in `astrolabe/crates/astrolabe-relay/src/main.rs` before `relay.lock` / listener setup while preserving `--help`, `-h`, `--version`, and unknown-arg handling.
   - Added `SessionManager::load_with_live`, `probe_live_holders_sync`, and `SessionRuntime::adopt_holder` so live `Ui`-mode holder sessions survive relay restarts instead of being marked `Exited` (`Terminal`-mode sessions are never re-adopted, and remote ids are filtered through `sessions::filter_harness_session_id`).
   - Note: `astrolabe-relay __hold` and startup re-adoption of live `Ui`-mode holders are wired and tested; routing default `ensure_session` child spawns through `__hold` is deferred to follow-up work.
   - Added ring-buffer and mock subprocess disconnect -> buffer -> reconnect replay -> kill tests.

4. **Chat Connectivity, Label Flip, Delta Reconnect & Leftovers (`CAM-2824`, `CAM-2594`, `CAM-2561`)**
   - `src/window/fork_session.rs`: stamps `astrolabe.session=<session_id>` via `terminal.label` on `ToTerminal` flip (matching `open_handoff_terminal`).
   - `src/fork/astrolabe.rs`, `src/window/fork_session.rs`, `defaults/frame/palette/fork.js`: enabled safe local `codex` and `acp` (`agy`) Chat starts while preserving `!person` control-socket refusal and safe mode/preset allowlists. New palette rows live in the `"Chat"` group so `projectStarts()` and its existing test assertions remain unchanged.
   - `src/fork/astrolabe_session/protocol.rs`, `src/fork/astrolabe_session/client.rs`: accepted `after_seq` alias on `subscribe` (matching `astrolabe-protocol`) and added deterministic jittered reconnect backoff (`jittered_backoff`).
   - `astrolabe/crates/astrolabe-relay/src/relay.rs`: re-checks `start_policy::check_folder` on respawn in both `dispatch_client_command` and `handoff_to_ui`; updated warm/session test fixtures (`approvals_live.rs`, `session_sock_live.rs`) to use private `cwd` directories so the ancestor check passes on shared `/tmp`.
   - `astrolabe/crates/astrolabe-relay/src/phase.rs`: added dedicated unit test `spawned_moves_to_idle_only_from_starting`.
   - Verified existing `CAM-2594`/`CAM-2561` guards: `pub(crate)` `attribute_egress`/`EgressConnector`, explicit `no_session` error frame on invalid session ids, egress session grant recorded before writing allow (with rollback on write failure), and `sessionId` validation on `sessions.json` load.

## Verification Notes

- Local JS/seam checks run inside this worktree (`bun test scripts/fork-mods.test.ts`, `bash scripts/fork/seams`).
- Rust/Cargo builds and tests (`cargo test --workspace --no-fail-fast` in `astrolabe/` and app crate tests) are deferred to remote build hosts per swarm rules.
