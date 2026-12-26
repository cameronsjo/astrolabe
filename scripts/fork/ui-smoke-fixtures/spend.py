#!/usr/bin/env python3
# FORK(ui-smoke): writes two Claude Code transcripts with token usage, ended an hour ago, for the
# Cost pane's History (src/fork/spend.rs reads them from the account's home).
#
#   spend.py <~/.claude/projects>
import json, os, sys, time

at = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(time.time() - 3600))
for n, (cwd, branch, model, turns) in enumerate([("/work/alpha", "login-fix", "claude-opus-5-6", 3), ("/work/beta", "main", "claude-sonnet-5-6", 2)]):
    session = f"00000000-0000-4000-8000-00000000000{n}"
    folder = os.path.join(sys.argv[1], cwd.replace("/", "-"))
    os.makedirs(folder, exist_ok=True)
    row = {"sessionId": session, "cwd": cwd, "gitBranch": branch, "timestamp": at}
    with open(os.path.join(folder, f"{session}.jsonl"), "w") as f:
        for t in range(turns):
            usage = {"input_tokens": 4200, "output_tokens": 9100, "cache_read_input_tokens": 1_850_000, "cache_creation_input_tokens": 64_000}
            for line in (
                {**row, "type": "user", "message": {"role": "user", "content": "Go on"}},
                {**row, "type": "assistant", "message": {"id": f"msg_smoke_{n}_{t}", "model": model, "stop_reason": "end_turn", "usage": usage, "content": []}},
            ):
                f.write(json.dumps(line) + "\n")
