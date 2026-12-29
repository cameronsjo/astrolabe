# FORK(astrolabe-chat): a stand-in relay for the chat pane: it answers the hello on the session
# socket and seeds one short conversation, then holds the connection open. It takes no action: a
# message or a button sent to it goes nowhere. The choices of the question it seeds are in the shared
# state fixture.
#
#   python3 relay.py <socket-path> <session-id> <approval-id>
import json, os, socket, sys, threading, time

path, session, approval = sys.argv[1:4]
now = int(time.time() * 1000)
events = []


def add(event, minutes_ago, /, **fields):
    events.append({"seq": len(events) + 1, "tsMs": now - minutes_ago * 60000, "sessionId": session, "event": {"type": event, "sessionId": session, **fields}})


def say(message, minutes_ago, text):
    add("block.start", minutes_ago, messageId=message, blockIndex=0, kind="text")
    add("turn.delta", minutes_ago, messageId=message, blockIndex=0, channel="text", text=text)
    add("block.stop", minutes_ago, messageId=message, blockIndex=0)


def tool(tool_id, minutes_ago, name, given, output="", took=None):
    add("tool.call", minutes_ago, toolUseId=tool_id, name=name, input=given)
    add("tool.result", minutes_ago, toolUseId=tool_id, output=output, isError=False, **({"durationMs": took} if took else {}))


add("session.state", 95, state="working", harness="claude-code", cwd="/work/alpha", model="opus", effort="medium", permissionMode="manual")
add("session.capabilities", 95, models=["opus", "sonnet"], slashCommands=[], modelInfo=[
    {"value": "opus", "resolved": "claude-opus-5-6", "description": "Opus 5.6 · For complex work", "autoMode": True}])
for detail, failed in [("<using-notes>\n# Using notes\n\n- **Bugs:** find the cause first\n- **Features:** write a spec\n</using-notes>", False), ("exit 1", True), (None, False), (None, False)]:
    detail = json.dumps({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": detail}}) if detail and not failed else detail
    add("system.notice", 95, subtype="hook_response", message="SessionStart:startup", **({"detail": detail} if detail else {}), hook={"event": "SessionStart", "failed": failed, **({"exitCode": 1} if failed else {})})
add("user.message", 95, messageId="u1", text="The client calls the server three times at once when it drops. Space the calls out, and show me it works.")
say("a1", 94, "It counts three calls but never waits between them. I'll add a wait that grows, with a little randomness, then run it against a server that `drops on purpose`.")
tool("t1", 93, "Read", {"file_path": "src/retry.js"})
tool("t2", 93, "Read", {"file_path": "src/client.js"})
tool("t3", 93, "Read", {"file_path": "src/config.js"})
tool("t4", 90, "Edit", {"file_path": "src/retry.js", "old_string": "const wait = 0;", "new_string": "const base = 1000 * 2 ** attempt;\nconst wait = Math.min(base, 8000) + jitter(250);"})
tool("t5", 88, "Task", {"description": "Check the change"}, "One note, fixed.")
tool("t6", 80, "Bash", {"command": "bun test retry"}, "42 pass", 6100)
say("a2", 79, "Calls now go out at 0, 1 and 3 seconds, with up to a quarter second of randomness on each wait.")
add("user.message", 4, messageId="u2", text="Good. Add the lockfile and push it.")
add("approval.request", 3, id=approval, title="Network", kind="egress")
add("todo.update", 3, items=[{"id": str(i), "content": name, "status": status} for i, (name, status) in enumerate([
    ("Find it", "completed"), ("Add a wait", "completed"), ("Test", "completed"), ("Push", "in_progress"), ("Open the PR", "pending")])])
add("form.request", 2, id="apr_3c4d5e6f7a8b", title="Where should the notes live?", inputKind="question")
add("usage.update", 3, inputTokens=1200, outputTokens=800, costUsd=1.24, contextPct=41.0)


def serve(conn):
    try:
        send = lambda frame: conn.sendall((json.dumps(frame) + "\n").encode())
        for line in conn.makefile("r", encoding="utf-8"):
            op = json.loads(line).get("op")
            if op == "hello":
                send({"frame": "hello", "protocol": 1})
            elif op == "subscribe":
                send({"frame": "seed", "session_id": session, "earliest_seq": 1, "latest_seq": len(events), "events": events})
                send({"frame": "live", "session_id": session, "seq": len(events)})
    except (OSError, ValueError):
        conn.close()


listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
listener.bind(path)
os.chmod(path, 0o600)
listener.listen()
while True:
    threading.Thread(target=serve, args=(listener.accept()[0],), daemon=True).start()
