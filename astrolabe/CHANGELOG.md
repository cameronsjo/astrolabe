# Changelog

All notable changes to Astrolabe are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- `state.json` `sessions` entries carry `topic` (once there is one), `state` (`starting`, `idle`, `working`, `blocked`, `done` or `exited`) and `createdAtMs`, so herdr-app can list relay sessions by name and state.
- `state.json` lists every relay session under `sessions`, with its harness, space, mode, whether it is live, a pane handle for its session page, and its network entry: posture (always `unknown` for now), the hosts granted for the session through the relay, and whether that list is known and why not.
- Egress asks carry `sessionAttributed` and, when the claim differs, `claimedSessionId`. An ask is tied to a session only when it comes from that session's own live Pi child; every other ask is listed as `unattributed` and offers only `once` and `deny`.
- An egress ask whose requester hangs up resolves as `requester_gone`.
- A Pi session with a live child reads `grantsKnown: false` with `unknownReason: "sandbox_unconfirmed"` until the first attributed ask from its current child reaches the relay; a restarted child starts unconfirmed again.
- `approval.resolved` in `events.jsonl` records the `optionId` the operator chose and, for an allow, its `scope`.
- Harness approvals in `state.json` carry `cwd` (the folder the child runs in) and `lastLines` (up to 3 lines of the child's latest assistant text, at most 200 characters each, with escape sequences, control characters, bidi controls and common zero-width characters removed; clients still escape it), for the approval card's "Runs in" and "Last from" (CAM-2611). `lastLines` is display only; `cwd` is compared only by `shown` v3. Egress items carry neither.
- `shown` contract v3: an Approve may carry `"v":3` and `cwd`, and the relay then compares the item's `cwd` too. Versions never mix (`shown_version` refusal), `shown` refuses unknown fields, and `state.json` lists `shownVersions` (`[2,3]`) (CAM-2611). A client that falls back to v2 must mark the folder unverified.
- **Breaking for older herdr-app builds:** an Approve on an item with a `cwd` (every harness approval) must be `shown` v3: v2 is refused as `shown_version`, field `v`. Egress items still take v2. Update herdr-app (#216 or later) before the relay (CAM-2611).
- A Deny may carry `reason` (at most 2000 characters; no control characters but newline and tab, and no invisible or reordering characters; a refusal is `approval.refused` `deny_reason`). Claude gets it in its deny message; Pi and egress answers carry no text. The reply says `reasonDelivered`, `state.json` lists `denyReason: true`, and `astrolabe-ctl deny <id> --reason <text>` builds the request (CAM-2385).
- `hook.sock` (CAM-2611 A2), off unless the relay starts with `ASTROLABE_HOOK_SOCK=1`. An agent's `PermissionRequest` hook (`astrolabe-hook`, to come) sends one request and waits; the relay lists it as an `hk_` item with `sessionId: "unattributed"`, `cwd`, `lastLines`, and a `hook` object (the connecting pid, its parent and the parent's executable, and the hook's claims), offering allow once or deny. The operator answers it from the app as usual (approver check, `shown` v3). Expiry, a refused request and shutdown answer `none` (no decision), which leaves the agent's own prompt in charge; a hang-up resolves as `requester_gone`. `events.jsonl` records these with `decision: "none"`. The socket takes requests only.
- `astrolabe-hook claude` (CAM-2611 A3): Claude Code's `PermissionRequest` hook for `hook.sock`. It prints only an allow, or a deny with the operator's reason, for an answer matching its request and input hash, and nothing on any failure. Setup and the settings snippet: `docs/astrolabe-hook.md`.
- `astrolabe-hook codex` (CAM-2611 H6): the same hook for Codex CLI's `PermissionRequest` (`~/.codex/hooks.json`). It gates `Bash` only and sends no transcript lines. Hook requests take `harness: "codex"`, and their items name `harness: "codex"` in `state.json` and `approval.resolved`; no relay session can be started as Codex. herdr-app must accept `codex` as an item harness before it can answer these items (in `shown` it is compared as that string).

### Changed

- An operator answer whose frame the writer took but never finished writing no longer holds the operator connection open indefinitely: after 30 s more it is recorded `resolvedBy: delivery_unknown` with the operator's decision. Its reply carries the new error code `delivery_unknown`, whose hint says to check the agent before asking again, because a retry could repeat the tool call.
- An operator answer to a Pi dialog is never written after Pi's own `timeout` has passed: the write window is cut to what is left, and an Approve that misses it is recorded `write_failed` (deny) instead of `allow`. An answer that arrives after the timeout queues nothing. A Deny, and an Approve whose write has already started, still run to the usual ack window.
- The commit `astrolabe-relay --version` reports is refreshed after a commit in a repository on git's reftable backend too, and with git older than 2.31, which lacks `--path-format=absolute` (CAM-3257).
- `scripts/install.sh install` renders `distribution/com.cameronsjo.astrolabe-relay.plist.in` with the installing user's `$HOME` into `~/Library/LaunchAgents/` and reloads it (`launchctl bootout`, then `bootstrap gui/<uid>`), so the relay has a launchd agent on any machine, not only the one whose home the old plist hardcoded. `rollback` reloads an installed agent. `--no-launchd` skips it, as does a home or bin/state path the plist cannot hold (`& < > " ' \` or a newline); the rest of the install still runs. The agent uses `KeepAlive` with `SuccessfulExit=false`: launchd restarts the relay after a nonzero exit or death by a signal (a crash), and leaves it down after exit 0 (`astrolabe-ctl stop`, a handled SIGTERM or SIGINT, the idle exit, or a second relay that finds the lock held). A relay that can no longer accept on `operator.sock`, `hook.sock` or `egress.sock` now exits 1 after its clean shutdown, so launchd starts a fresh one instead of leaving a daemon that serves nothing. The checked-in plist is now the `.plist.in` template.
- A session child that exits by any path is killed and reaped; its grants are cleared and its pending egress asks are denied, as `child_exit` or, when the child's socket closes first, `requester_gone`.
- Relay shutdown also denies pending egress asks and waits for every child to be reaped before its last `state.json` write. Harness approvals and egress asks arriving during shutdown, and egress asks naming a hostname over 253 bytes, are denied without being listed.
- Client commands must name a session id of 1-64 ASCII letters, digits, `-` or `_`, and never `unattributed`; a command naming any other id is refused. On `session.sock` the refusal is an `error` frame with code `no_session`; on a session page's WebSocket, a command for an invalid id or another session gets a `system.notice` frame (`subtype: "command_refused"`, `seq` 0, `detail: "code=no_session"`, or `code=not_allowed` for a command type the page may not send) instead of only a relay log line (CAM-2594).
- `operator.sock` `kill`, `handoff_to_terminal` and `handoff_to_ui` check `session_id` as `session.sock` does: an invalid id is refused with code `no_session` and `invalid session_id: <id>`, control characters escaped, before anything acts on it. Their other errors escape the id too (CAM-2594).
- `state.json` is no longer rewritten when only an item's countdown would change.
- A session-scope egress grant for the session's current child is recorded before the allow is written to the requester, and the relay waits up to 1 s for `state.json` to list it. An allow that could not be written takes its grant back, unless another delivered answer allowed the same host (CAM-2594).
- `sessions.json` rows whose `sessionId` fails the client session-id check are dropped on load like other unreadable rows: logged, the original file set aside, the other rows kept (CAM-2594).

### Removed

- The `set_space_network` operator request and the `spaces` key in `state.json`.

### Security

- Requester-supplied text (request ids, claimed session ids) is escaped before it is logged, so control characters cannot forge log lines.
