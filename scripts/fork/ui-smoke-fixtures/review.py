#!/usr/bin/env python3
# FORK(ui-smoke): review items in a folder, as a session raises them (docs/fork/review-items.md),
# for the Needs you panel's shot: a blocking plan, a slate of questions, a handoff, and a plan
# that changed after it was raised. Usage: review.py <review_dir> <plan.md> [--revise]
# --revise: instead, raise a second version of the plan and remove the first, as a session does
# once it has the person's feedback.
import hashlib, json, os, sys, time
root, plan = sys.argv[1], sys.argv[2]
revise = "--revise" in sys.argv[3:]
now = int(time.time() * 1000)
def sha(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()
def write(path, text):
    with open(path, "w") as f:
        f.write(text)
os.makedirs(root, exist_ok=True)
if revise:
    import shutil
    text = open(plan).read().replace("1. Add a retry count.\n2. Back off between tries.\n", "1. Retry once, after 50 ms.\n2. Back off between tries.\n3. Log a refresh that fails twice.\n")
    folder = os.path.join(root, "plan-2")
    os.makedirs(folder)
    file = os.path.join(folder, "plan.md")
    write(file, text)
    write(os.path.join(folder, "item.json.tmp"), json.dumps({
        "v": 1, "id": "plan-2", "kind": "plan", "ask": None, "run": "ui-smoke-revised", "title": "Retry the token refresh",
        "file": file, "sha": sha(file), "urgency": "blocking", "raised_ms": now, "expires_ms": None, "cwd": os.path.dirname(plan)}))
    os.rename(os.path.join(folder, "item.json.tmp"), os.path.join(folder, "item.json"))
    shutil.rmtree(os.path.join(root, "retry-plan"))
    sys.exit(0)
slate = os.path.join(root, "release-calls.json")
write(slate, json.dumps({"title": "3 calls on the release branch", "decisions": []}))
notes = os.path.join(root, "cache-rework.md")
write(notes, "# Cache rework\n\nWhere it stopped and what is left.\n")
old = os.path.join(root, "parser-split.md")
write(old, "# Split the parser\n\nThe second version.\n")
items = [
    ("retry-plan", "plan", None, "Retry the token refresh", plan, sha(plan), "blocking", 2),
    ("release-calls", "slate", None, "3 calls on the release branch", slate, sha(slate), "soon", 5),
    ("cache-rework", "handoff", None, "Pick up the cache rework", notes, sha(notes), "fyi", 60 * 26),
    # Raised against the first version: the file changed since, so the item is superseded.
    ("parser-split", "plan", None, "Split the parser", old, "0" * 64, "soon", 12),
]
for i, (id_, kind, ask, title, file, digest, urgency, ago_min) in enumerate(items):
    folder = os.path.join(root, id_)
    os.makedirs(folder, exist_ok=True)
    write(os.path.join(folder, "item.json"), json.dumps({
        "v": 1, "id": id_, "kind": kind, "ask": ask, "run": f"ui-smoke-{i}", "title": title,
        "file": file, "sha": digest, "urgency": urgency, "raised_ms": now - ago_min * 60000,
        "expires_ms": None, "cwd": os.path.dirname(plan)}))
