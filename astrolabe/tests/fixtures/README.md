# Harness frame fixtures

Frames the relay reads from and writes to harness children. Captured live on 2026-12-02 for `CAM-1902`.

| Tool | Version |
| --- | --- |
| `claude --version` | `2.1.334 (Claude Code)` |
| `pi --version` | `1.6.1` |

## Claude Code

Capture command, run from an empty scratch directory with `CLAUDECODE` unset, using the exact argument list from `claude_stream_args(None)`:

```bash
CLAUDECODE= ~/.local/bin/claude -p --output-format stream-json --input-format stream-json \
  --verbose --include-partial-messages --permission-prompt-tool=stdio
```

A driver wrote the `initialize` control request and one user message asking for two Bash calls, then answered every `can_use_tool` control request on stdin.

- `claude-can-use-tool.jsonl`: the `control_request` Claude emitted. The key set is verbatim; the `input` values were shortened and the plan path replaced with a placeholder. The tool was `ExitPlanMode` because the operator's default permission mode is plan.
- `claude-control-response-allow.json`: the frame the driver wrote back. Claude accepted it and went on to run the tool, so this shape is confirmed live.
- `claude-control-response-deny.json`: built from the schema string in the 2.1.334 binary (`{behavior: 'deny', message: string}`). It was not exercised live in this capture.
- `claude-ask-user-question.jsonl`: written by hand, not captured. Its `input` follows the published `AskUserQuestionInput` type (`@anthropic-ai/claude-agent-sdk` 0.3.358) and its envelope the captured `can_use_tool` frame. Its `answers` stands for one the agent filled in itself, which the relay must drop. Replace it with a live capture when there is one.

## Pi

Capture command, run from an empty scratch directory with a one-command extension that calls `ctx.ui.confirm` twice (one with `{ timeout: 60000 }`) and `ctx.ui.select` twice:

```bash
pi --mode rpc --no-extensions -e ext.ts --no-session --offline --no-skills --no-context-files
```

The driver sent `{"type":"prompt","message":"/astrocap"}` and answered the four dialogs in order. The extension reported `{"ok":true,"no":false,"v":"beta"}` (the cancelled select resolves to `undefined`), which confirms each response shape below.

- `pi-confirm.jsonl`, `pi-select.jsonl`: the `extension_ui_request` frames, verbatim.
- `pi-response-confirm-true.json`, `pi-response-confirm-false.json`, `pi-response-select-value.json`, `pi-response-cancelled.json`: the answers, verbatim.

## Test harness

`fake-harness.sh` stands in for `claude` or `pi` in `crates/astrolabe-relay/tests/approvals_live.rs` and `network_live.rs`. It prints a fixture file to stdout and logs every stdin line; see its header for the modes. `FAKE_MODE=egress` hands over to `fake-egress-child.pl`, a fake Pi child that asks for egress on the relay's `egress.sock` itself (its header lists the `FAKE_EGRESS_*` and `FAKE_AFTER` controls).
