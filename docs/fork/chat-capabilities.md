# Chat Harness Capabilities

This document records the Chat lanes supported by `astrolabe-relay` and the GUI client, their wire protocols, safety boundaries, and known limits.

## Harness Matrix

| Harness | `HarnessKind` | Transport | Session prefix | Safe modes | Approval answer | Terminal handoff |
| --- | --- | --- | --- | --- | --- | --- |
| Claude Code | `claude-code` | `stream-json` NDJSON over stdio | `cc-` | `default`, `manual`, `plan`, `acceptEdits`, `auto` (GUI palette omits `auto`) | `control_response` (`allow` echoes `updatedInput`; `deny` carries reason) | Supported (`claude --resume <uuid>`) |
| Pi | `pi` | `--mode rpc` NDJSON over stdio | `pi-` | None (`permission_mode` refused) | `extension_ui_response` (`confirm`/`select`; fail-closed cancel) | Supported (`pi --session <file>`) |
| Codex App Server | `codex` | `codex app-server --listen stdio://` JSON-RPC | `cx-` | `read-only` (default), `workspace-write`; `approvalPolicy` always `on-request` | `{"decision":"accept"}` (single-use) / `{"decision":"decline"}` | Not supported yet |
| ACP v1 client | `acp` | JSON-RPC 2.0 over stdio (`protocolVersion: 1`) | `acp-` | None (`permission_mode` refused); fixed preset allowlist via `PATH` | `{"outcome":{"outcome":"selected","optionId":...}}` (`allow_once` only) / `cancelled` | Not supported yet |

## ACP Presets (`PATH` Lookup Only)

The relay never executes caller-supplied executable paths or hardcoded home directories. Only the fixed presets below are accepted in `session_new.preset`:

| Preset | Executable | Args |
| --- | --- | --- |
| `agy` (default) | `agy` | `["acp", "--stdio"]` |
| `gemini` | `gemini` | `["--acp"]` |
| `claude-acp` | `claude-agent-acp` | `[]` |
| `codex-acp` | `codex-acp` | `[]` |
| `pi-acp` | `pi-acp` | `[]` |
| `opencode` | `opencode` | `["acp"]` |

`codex-acp` is untested: it has not been exercised live.

`claude-acp` always starts in `default`, the mode that asks: the relay sets it with `session/set_mode` after `session/new` and `session/load`, holds the first prompt until the adapter confirms it, and stops the session if it doesn't. Auto and skipping permissions are turned off in `_meta`. Every other preset starts in its agent's own mode.

## Streaming & Event Mapping

All lanes normalize onto existing `RelayEvent` variants so `astrolabe/tests/fixtures/relay-events.jsonl` and the GUI drift test remain compatible:

- **ACP `session/update`**: `agent_message_chunk` -> `turn.delta` (`text`), `agent_thought_chunk` -> `turn.delta` (`thinking`), `tool_call` -> `tool.call`, `tool_call_update` -> `tool.progress` / `tool.result`, `plan` -> `todo.update`, `available_commands_update` -> `session.capabilities`.
- **ACP `session/request_permission`**: queued as `approval.request` carrying `cwd` (requires `shown` v3 on Approve). Only options with `kind: "allow_once"` resolve to allow; `allow_always`, `reject_once`, `reject_always`, Deny, timeout, child exit, hang-up, and unknown option ids fail closed with `cancelled`.
- **Codex App Server**: `initialize` -> `initialized` -> `thread/start` or `thread/resume`, `turn/start`, mid-turn `turn/steer` (when `behavior == "steer"` and a turn is active), `turn/interrupt`. `item/agentMessage/delta` -> `turn.delta` (`text`), reasoning deltas -> `turn.delta` (`thinking`), `item/started`/`outputDelta`/`completed` -> `tool.call`/`tool.progress`/`tool.result`, `turn/diff/updated` -> one `system.notice` (`subtype: "turn_diff"`) per turn, holding the last diff and sent just before `turn.end` (or when the child exits), `turn/plan/updated` -> `todo.update`, `thread/tokenUsage/updated` -> `usage.update`.
- **Codex approvals**: `item/commandExecution/requestApproval` and `item/fileChange/requestApproval` queue as `approval.request` carrying `cwd` (`shown` v3). Only single-use `"accept"` is sent on Approve; never `acceptForSession` or policy amendments. Deny, timeout, exit, and hang-up fail closed with `"decline"`.
- **Other server requests**: a request (`id` + `method`) neither lane queues is refused at once, so it grants nothing and the turn does not hang. Codex: `item/permissions/requestApproval` gets an empty permission profile (its schema has no decline), `mcpServer/elicitation/request` gets `decline`, the legacy `applyPatchApproval` and `execCommandApproval` get `denied`. ACP: `elicitation/create` gets `decline`. Everything else, including `item/tool/requestUserInput` and ACP `fs/*` and `terminal/*`, gets JSON-RPC `-32601`. The relay logs each refusal; the chat shows nothing for it.

## Safety & Network Posture

- Codex and ACP report `grantsKnown: false` with `unknownReason: "not_sandboxed"` in `state.json` (only Pi has relay-mediated egress grants).
- Codex refuses `danger-full-access`, `never`, and any unknown mode.
- Both lanes are started only from the GUI (`decide_starter`) and local spaces (`!person` control-socket calls are refused).
