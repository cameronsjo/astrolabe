#!/usr/bin/env python3
# FORK(astrolabe-range): what the Guard Range pane reads, written under a made-up Claude Code folder:
# three old sessions with commands, and a plugin whose hooks name the stand-in guards.
#
#   range.py <claude config folder> <project folder>
import json, os, sys

config, folder = sys.argv[1], sys.argv[2]
DULL = ["git status", "ls src", "npm test", "git diff", "rg \"retry\" src", "npm run build", "git log --oneline -5", "sed -n 1,80p src/session.ts", "gh pr view 214", "npm run lint"]
SESSIONS = [
    ("7a1b2c3d-0001-4a61-8b72-c3d4e5f60001", "Login fix", 142, 7, "2026-12-11T13", {
        18: ("git add -A", "ran"), 31: ("cat .env.example", "ran"), 37: ("cat .env", "stopped"), 52: ("git reset --hard HEAD~1", "ran"),
        81: ("git push --force origin main", "stopped"), 97: ("git reset --hard origin/login-fix", "ran"), 133: ("gh pr create --title \"Retry a slow sign-in\"", "ran")}),
    ("7a1b2c3d-0002-4a61-8b72-c3d4e5f60002", "Move the media server", 88, 3, "2026-12-10T09", {
        12: ("docker rm -f media", "ran"), 13: ("docker rm -f media", "ran"), 40: ("cat .env", "ran"), 61: ("docker rm old-proxy", "ran")}),
    ("7a1b2c3d-0003-4a61-8b72-c3d4e5f60003", "Release notes", 46, 5, "2026-12-09T16", {41: ("gh pr create --fill", "ran")}),
]


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


for n, (id, title, count, seed, hour, special) in enumerate(SESSIONS):
    rows = [{"type": "user", "sessionId": id, "cwd": folder, "timestamp": f"{hour}:00:00Z", "message": {"role": "user", "content": title}}]
    for i in range(count):
        command, then = special.get(i, (DULL[(i * seed + (i >> 2)) % len(DULL)], "ran"))
        at = f"{hour}:{i * 59 // count:02d}:{i % 60:02d}Z"
        rows.append({"type": "assistant", "sessionId": id, "cwd": folder, "timestamp": at, "message": {"content": [{"type": "tool_use", "id": f"toolu_{n}_{i}", "name": "Bash", "input": {"command": command}}]}})
        answer = {"type": "tool_result", "tool_use_id": f"toolu_{n}_{i}", "content": "ok"}
        if then == "stopped":
            answer.update(is_error=True, content="PreToolUse:Bash hook error: stopped")
        rows.append({"type": "user", "sessionId": id, "timestamp": at, "message": {"content": [answer]}})
    rows.append({"type": "ai-title", "aiTitle": title, "sessionId": id})
    path = os.path.join(config, "projects", "-work-range", id + ".jsonl")
    write(path, "".join(json.dumps(r) + "\n" for r in rows))
    os.utime(path, (1796990000 - n * 86400,) * 2)

plugin = os.path.join(config, "plugins", "range-fixture")
bash = lambda command, rule=None: {"matcher": "Bash", "hooks": [{"type": "command", "command": command, **({"if": rule} if rule else {})}]}
write(os.path.join(plugin, "hooks", "hooks.json"), json.dumps({"hooks": {"PreToolUse": [
    bash("exec cadence-hooks group cadence/git-safety cadence/prevent-secret-leaks || exec \"${CLAUDE_PLUGIN_ROOT}/hooks/run-cadence-hooks.sh\" group cadence/git-safety cadence/prevent-secret-leaks"),
    bash("exec cadence-hooks guardrails guard-container-rm", "Bash(*docker*)"),
    bash("exec cadence-hooks group guardrails/warn-pr-issue-link guardrails/warn-stale-pr-body", "Bash(*gh pr *)"),
]}}))
installed = os.path.join(config, "plugins", "installed_plugins.json")
if not os.path.exists(installed):
    write(installed, json.dumps({"version": 2, "plugins": {"range@fixture": [{"scope": "user", "installPath": plugin}]}}))
