// FORK(astrolabe-range): the replay itself, a Python 3 program with no packages. The pane runs it as
// `python3 -I -c REPLAY_PY sessions [folder]` (the old Claude Code sessions that ran commands) and
// `... replay <session.jsonl>` (each of its commands, asked of the real `cadence-hooks` guards).
//
// It only asks. No command from a session is ever run: each one goes to `cadence-hooks group` as the
// same JSON Claude Code would send, and the guard answers. The guards' own notes and counts go to a
// temporary folder that is deleted after (or by the next replay, if this one is stopped), so a replay never lands in the real ones.
// Text that looks like a token or a password is masked before it goes back, and it reads no file outside Claude Code's folder.
//
// Kept as text because mods hold no programs; scripts/fork/astrolabe-range.test.ts runs it.
// A name here must not be one a file beside it exports (a test reads both as one), hence io.open.
// No backtick and no dollar-brace in it: both would end or change the JavaScript string.
export const REPLAY_PY = String.raw`import io
import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tempfile
import time
from datetime import datetime

MAX_COMMANDS = 2000
MAX_SHOWN = 4000
MAX_LINE = 16 * 1024 * 1024
LIST_FILES = 40
LIST_BYTES = 600 * 1024 * 1024
CONFIRM_TTL = 600
TICK = chr(96)

# Guards that answer from how things stand right now: the branch, the files, the open pull request,
# other running sessions. Asked about an old command, they would judge today. They sit a replay out.
LIVE = set("""
enforce-worktree warn-main-branch warn-untracked warn-branch-base warn-branch-drift warn-branch-intent
warn-worktree-location warn-subagent-worktree session/guard warn-gh-merge-preflight guard-gh-merge
warn-stale-pr-body warn-unreviewed-ready-flip nudge-polish-before-pr warn-docs-update warn-changelog-entry
warn-plan-ready-flip warn-chezmoi-apply warn-post-provenance inject-gh-write-context prevent-secret-push
warn-entry-posture verify-pr-autoclose watch-created-pr
""".split())

HIDDEN = re.compile("[\\x00-\\x08\\x0b-\\x1f\\x7f-\\x9f\\u200b-\\u200f\\u2028-\\u202e\\u2060-\\u2069\\ufeff]")
# Tokens by the shapes their makers give them, then values by what they are called. It is a net, not a
# proof: a secret with no known shape and no telling name shows.
SECRET = re.compile(
    r"(?<![A-Za-z0-9_-])(?:gh[pousr]_[A-Za-z0-9]{8,}|github_pat_[A-Za-z0-9_]{8,}|(?:sk|rk|pk|whsec|shpat|npm|hf|ops|op|dop_v1|lin_api|lin_oauth|glpat|pypi|tskey|xox[abeprs])[-_][A-Za-z0-9_-]{12,}"
    r"|A[KS]IA[0-9A-Z]{12,}|AIza[A-Za-z0-9_-]{20,}|ya29\.[A-Za-z0-9_-]{12,}|SG\.[A-Za-z0-9_-]{12,}[A-Za-z0-9_.-]*|eyJ[A-Za-z0-9_-]{8,}(?:\.[A-Za-z0-9_-]*){0,2})"
    r"|(?<=hooks\.slack\.com/services/)[^\s\"']+|(?<=/api/webhooks/)[^\s\"']+"
    r"|(?<=-----BEGIN )[A-Z ]{0,40}PRIVATE KEY-----[^-]*"
)
VALUE = r"(\"[^\"\n]*\"?|'[^'\n]*'?|[^\s\"'|;&)]+)"
WORD = r"(?:password|passwd|passphrase|secret|token|credential|api[_-]?key|access[_-]?key|private[_-]?key|encryption[_-]?key|(?<=[_-])pass|(?<=[_-])pwd|(?<=[_-])pat)"
NAMED = [
    re.compile(r"(?i)((?<![A-Za-z0-9_])[A-Za-z0-9_-]{0,60}?" + WORD + r"[A-Za-z0-9_]{0,40}[\"']?\s{0,4}[=:]\s{0,4})" + VALUE),
    re.compile(r"(?i)((?<!\S)--?[a-z0-9-]{0,40}?" + WORD + r"[a-z0-9-]{0,40}\s{1,4})" + VALUE),
    re.compile(r"(?i)(\b(?:bearer|basic)\s{1,4})([A-Za-z0-9+/=._~-]{8,})"),
    re.compile(r"((?<!\S)(?:-u|--user|--proxy-user)[\s=]{0,4}[\"']?[^\s:\"']{0,100}:)([^\s\"']+)"),
    re.compile(r"((?<!\S)(?:mysql|mysqldump|mysqladmin|mariadb)\s[^\n|;&]{0,400}?\s-p)([^\s]+)"),
    re.compile(r"((?<!\S)sshpass\s{1,4}-p\s{0,4})" + VALUE),
    re.compile(r"(://[^\s/:@\"']{0,200}:)([^\s/@\"']{1,400})(?=@)"),
]


def say(kind, text):
    json.dump({"error": kind, "says": clean(text)}, sys.stdout)
    sys.exit(0)


def clean(text):
    return HIDDEN.sub("", str(text or ""))


# A variable or a placeholder is no secret, and it says what the command did.
def hide(m):
    value = m.group(2)
    named = re.match(r"\"?(?:\$[A-Za-z_{(]|<)", value)
    return m.group(0) if named or not value.strip("\"'") else m.group(1) + "•••"


# What the pane shows and the fix list keeps: a token in an old command stays in the old session.
def masked(text):
    text = SECRET.sub("•••", clean(text))
    for one in NAMED:
        text = one.sub(hide, text)
    return text


# A row from an old session. It may hold anything, so whatever can't be read is skipped.
def parsed(line):
    try:
        row = json.loads(line)
    except (ValueError, RecursionError):
        return {}
    return row if isinstance(row, dict) else {}


def load_json(path):
    try:
        with io.open(path, encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def each_row(path):
    with io.open(path, "rb") as f:
        while True:
            line = f.readline(MAX_LINE)
            if not line:
                return
            row = parsed(line)
            if row:
                yield row


def when(row):
    try:
        return datetime.fromisoformat(str(row.get("timestamp")).replace("Z", "+00:00")).timestamp()
    except ValueError:
        return 0


def parts(row):
    message = row.get("message")
    content = message.get("content") if isinstance(message, dict) else None
    return [p for p in content if isinstance(p, dict)] if isinstance(content, list) else []


def typed(row):
    message = row.get("message")
    content = message.get("content") if isinstance(message, dict) else None
    if row.get("type") != "user" or row.get("isMeta") or row.get("isSidechain") or not message:
        return ""
    text = content if isinstance(content, str) else " ".join(str(p.get("text") or "") for p in parts(row) if p.get("type") == "text")
    text = clean(text).strip()
    return "" if text.startswith("<") else " ".join(text.split())


# ---- the list of old sessions ----


def describe(path):
    name = first = cwd = ""
    count = 0
    with io.open(path, "rb") as f:
        for line in f:
            if b'"Bash"' in line:
                count += line.count(b'"name":"Bash"') + line.count(b'"name": "Bash"')
            if (b"-title" in line or b'"summary"' in line) and len(line) < 65536:
                row = parsed(line)
                got = row.get("customTitle") or (row.get("aiTitle") if row.get("type") == "ai-title" else None) or (row.get("summary") if row.get("type") == "summary" else None)
                if isinstance(got, str) and (row.get("customTitle") or not name):
                    name = got
            elif (not first or not cwd) and b'"user"' in line and len(line) < 1048576:
                row = parsed(line)
                cwd = cwd or str(row.get("cwd") or "")
                first = first or typed(row)
    return " ".join(masked((name or first)[:600]).split())[:80], " ".join(clean(cwd).split()), count


# Whether a session ran in this project: inside it, or in a folder that holds it. A home folder holds everything.
def same_place(cwd, folder):
    a, b, home = cwd.rstrip("/") + "/", folder.rstrip("/") + "/", os.path.expanduser("~").rstrip("/") + "/"
    return len(a) > 1 and len(b) > 1 and (a.startswith(b) or (b.startswith(a) and not home.startswith(a)))


def sessions(config, folder):
    root, found = os.path.join(config, "projects"), []
    try:
        projects = [e.path for e in os.scandir(root) if e.is_dir()]
    except OSError:
        projects = []
    for project in projects:
        try:
            for e in os.scandir(project):
                if e.name.endswith(".jsonl") and e.is_file(follow_symlinks=False):
                    s = e.stat(follow_symlinks=False)
                    found.append((s.st_mtime, s.st_size, e.path))
        except OSError:
            continue
    found.sort(reverse=True)
    # This project's own first, so an old one of them isn't lost behind newer sessions elsewhere.
    slug = re.sub(r"[^A-Za-z0-9]", "-", folder.rstrip("/")) if folder else None
    near = [f for f in found if slug and os.path.basename(os.path.dirname(f[2])).startswith(slug)]
    picked, spent, out = [], 0, []
    for f in near[: LIST_FILES // 2] + found:
        if f not in picked and len(picked) < LIST_FILES:
            picked.append(f)
    for mtime, size, path in picked:
        spent += size
        if spent > LIST_BYTES:
            break
        try:
            name, cwd, count = describe(path)
        except (OSError, ValueError, TypeError, AttributeError):
            continue
        if count:
            out.append({"path": path, "name": name or os.path.basename(path)[:8], "folder": cwd, "at": int(mtime * 1000), "commands": count, "here": bool(folder) and same_place(cwd, folder)})
    out.sort(key=lambda s: (not s["here"], -s["at"]))
    json.dump({"sessions": out}, sys.stdout)


# ---- which guards are wired ----


def plugin_folders(config, settings):
    on = settings.get("enabledPlugins") if isinstance(settings.get("enabledPlugins"), dict) else {}
    installed = load_json(os.path.join(config, "plugins", "installed_plugins.json")) or {}
    for key, value in (installed.get("plugins") or {}).items():
        if on.get(key) is False:
            continue
        for one in value if isinstance(value, list) else [value]:
            path = one.get("installPath") if isinstance(one, dict) else None
            if isinstance(path, str) and os.path.isdir(path):
                yield path
                break


def fits_bash(matcher):
    if matcher in (None, "", "*"):
        return True
    try:
        return re.fullmatch(str(matcher), "Bash") is not None
    except re.error:
        return False


# The checks one hook runs, as "namespace/hook" names cadence-hooks takes in a group.
def members(command, root):
    m = re.search(r"cadence-hooks(?:\.sh)?[\"']?\s+((?:group|cadence|guardrails|obsidian|rules|session)\s[^|;&]*)", command)
    if not m:
        return []
    try:
        words = shlex.split(m.group(1).replace("$" + "{CLAUDE_PLUGIN_ROOT}", root))
    except ValueError:
        return []
    if words[0] == "group":
        return [w for w in words[1:] if "/" in w]
    if len(words) < 2:
        return []
    name = words[0] + "/" + words[1]
    return [name + ("=" + words[3] if len(words) > 3 and words[2] in ("--ledger", "--baseline") else "")]


def wiring(config):
    settings = load_json(os.path.join(config, "settings.json"))
    settings = settings if isinstance(settings, dict) else {}
    sources = [(settings.get("hooks"), config)]
    for root in plugin_folders(config, settings):
        sources.append(((load_json(os.path.join(root, "hooks", "hooks.json")) or {}).get("hooks"), root))
    out = []
    for hooks, root in sources:
        for entry in (hooks.get("PreToolUse") or []) if isinstance(hooks, dict) else []:
            if not isinstance(entry, dict) or not fits_bash(entry.get("matcher")):
                continue
            for hook in entry.get("hooks") or []:
                rule = hook.get("if") if isinstance(hook, dict) else None
                if rule and not re.fullmatch(r"Bash(\(.*\))?", str(rule), re.S):
                    continue
                want = str(rule)[5:-1] if rule and "(" in str(rule) else "*"
                glob = re.compile(".*".join(re.escape(p) for p in want.split("*")), re.S)
                for name in members(str(hook.get("command") or ""), root):
                    out.append((glob, name))
    return out, settings


def is_live(member):
    path = member.split("=")[0]
    return path in LIVE or path.split("/")[1] in LIVE


# ---- the replay ----


def result_state(part):
    content = part.get("content")
    text = content if isinstance(content, str) else " ".join(str(p.get("text") or "") for p in content if isinstance(p, dict)) if isinstance(content, list) else ""
    if part.get("is_error"):
        if re.search(r"PreToolUse:\w+ hook|Hook PreToolUse", text):
            return "stopped"
        return "declined" if "doesn't want to proceed" in text or "Permission for this" in text else "failed"
    return "ran"


def old_commands(path):
    found, by_id = [], {}
    session = ""
    for row in each_row(path):
        session = session or str(row.get("sessionId") or "")
        for part in parts(row):
            if part.get("type") == "tool_use" and part.get("name") == "Bash":
                command = part["input"].get("command") if isinstance(part.get("input"), dict) else None
                key = str(part.get("id") or len(found))
                if isinstance(command, str) and command.strip() and key not in by_id:
                    by_id[key] = one = {"id": key, "cmd": command, "input": part["input"], "cwd": str(row.get("cwd") or ""), "at": when(row), "then": None}
                    found.append(one)
            elif part.get("type") == "tool_result" and str(part.get("tool_use_id")) in by_id:
                by_id[str(part["tool_use_id"])]["then"] = result_state(part)
    return found, session


BOILER = re.compile(r"^\s*(If this fired in error|This call did not run|If the operator is away|A second attempt)")


def trimmed(text):
    paragraphs = [[l for l in p.split("\n") if not BOILER.match(l)] for p in clean(text).split("\n\n")]
    return "\n\n".join("\n".join(p) for p in paragraphs if any(l.strip() for l in p)).strip()


def spoken(done):
    out = done.stdout.strip()
    if out.startswith("{"):
        try:
            said = json.loads(out).get("hookSpecificOutput") or {}
            return trimmed("\n\n".join(str(said[k]) for k in ("permissionDecisionReason", "additionalContext") if said.get(k)))
        except ValueError:
            pass
    return trimmed(done.stderr or out)


# The words the guard names, that are in the command as they stand: the pane marks them.
def found_words(text, command):
    out = []
    for line in text.split("\n"):
        if "Found:" not in line and TICK not in line:
            continue
        said = line.split("Found:", 1)[-1]
        for piece in [said.split(" in " + TICK)[0].strip()] + said.split(TICK)[1::2]:
            if 1 < len(piece) < 200 and piece != command.strip() and piece in command and piece not in out:
                out.append(piece)
    return [w for w in out if not any(w != o and w in o for o in out)] if out else out


class Range:
    def __init__(self, binary, settings, session, scratch):
        env = {k: v for k, v in os.environ.items() if not re.match(r"CADENCE_|GIT_GUARDRAILS_|CLAUDE", k) or k == "CLAUDE_CONFIG_DIR"}
        asked = settings.get("env")
        for key, value in asked.items() if isinstance(asked, dict) else []:
            if re.match(r"CADENCE_|GIT_GUARDRAILS_|OBSIDIAN_", key):
                env[key] = str(value)
        self.binary, self.env, self.session, self.scratch = binary, env, session or "guard-range", scratch
        self.here = os.path.join(scratch, "here")
        self.markers = os.path.join(scratch, "markers")
        self.metrics = os.path.join(scratch, "metrics")
        for d in (self.here, self.markers, self.metrics):
            os.mkdir(d)
        self.read = {}
        self.kept = {}  # an "ask once" note: what it held, and when in the session it was written

    def ask(self, names, one, markers):
        payload = {"session_id": self.session, "transcript_path": "", "cwd": one["cwd"] or self.here, "permission_mode": "default",
                   "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": one["input"], "tool_use_id": one["id"]}
        env = dict(self.env, CADENCE_METRICS_DIR=self.metrics, CADENCE_MARKER_DIR=markers, CADENCE_NO_FEEDBACK_FOOTER="1")
        where = one["cwd"] if os.path.isdir(one["cwd"]) else self.here
        return subprocess.run([self.binary, "group"] + names, input=json.dumps(payload), capture_output=True, text=True, errors="replace", env=env, cwd=where, timeout=20)

    # What each guard decided since the last call: cadence-hooks keeps a row for each, and these are ours.
    def verdicts(self):
        out = []
        for name in ("denials.jsonl", "denials.testrows.jsonl"):
            path = os.path.join(self.metrics, name)
            try:
                with io.open(path, "rb") as f:
                    f.seek(self.read.get(name, 0))
                    data = f.read()
            except OSError:
                continue
            self.read[name] = self.read.get(name, 0) + len(data)
            for line in data.splitlines():
                try:
                    out.append(json.loads(line))
                except ValueError:
                    continue
        return out

    # The guards' notes, wherever under the folder they put them.
    def notes(self):
        return [os.path.join(d, n) for d, _, names in os.walk(self.markers) for n in names]

    # A guard that asks once keeps a note for ten minutes. A replay runs in seconds, so the wait is counted
    # here, by the session's own clock, for each note. The notes that hush a twin of the same call go every time.
    def expire(self, now):
        for path in self.notes():
            name = os.path.basename(path)
            at = self.kept.get(name.split(".")[0], (None, 0))[1]
            if name.startswith("dedupe-") or (now and at and now - at > CONFIRM_TTL):
                os.unlink(path)
        left = {os.path.basename(p) for p in self.notes()}
        self.kept = {n: v for n, v in self.kept.items() if n in left}

    def remember(self, now):
        for path in self.notes():
            name = os.path.basename(path)
            if name.startswith("confirm-") and "." not in name:
                with io.open(path, "rb") as f:
                    held = f.read(4096)
                if self.kept.get(name, (None, 0))[0] != held:
                    self.kept[name] = (held, now)

    def fire(self, names, one):
        self.expire(one["at"])
        before = os.path.join(self.scratch, "before")
        kept = os.listdir(self.markers)
        if kept:
            shutil.rmtree(before, ignore_errors=True)
            shutil.copytree(self.markers, before)
        done = self.ask(names, one, self.markers)
        self.remember(one["at"])
        by_hook = {}
        for row in self.verdicts():
            decision = {"deny": "stop", "ask": "ask", "nudge": "tip"}.get(row.get("decision"))
            if decision:
                by_hook.setdefault(row.get("hook"), (decision, row.get("rule")))
        hits = []
        for hook, (decision, rule) in by_hook.items():
            text = spoken(done)
            member = next((n for n in names if n.split("=")[0].split("/")[1] == hook), None)
            if len(by_hook) > 1 and member:
                # Alone, against the same notes as before, it says only its own part.
                alone = os.path.join(self.scratch, "alone")
                shutil.rmtree(alone, ignore_errors=True)
                if kept:
                    shutil.copytree(before, alone)
                else:
                    os.mkdir(alone)
                text = spoken(self.ask([member], one, alone))
                self.verdicts()
            if decision == "tip" and not text:
                continue  # it noted the call and kept quiet, as it does the second time
            hits.append({"guard": hook, "verdict": decision, "rule": rule, "text": masked(text[:6000])[:3000], "found": [masked(w) for w in found_words(text, one["cmd"])][:8]})
        order = {"stop": 0, "ask": 1, "tip": 2}
        return sorted(hits, key=lambda h: (order[h["verdict"]], h["guard"]))


# A replay the app had to stop leaves its folder. The next one clears those, once they are an hour old.
def sweep():
    here = tempfile.gettempdir()
    for name in os.listdir(here):
        path = os.path.join(here, name)
        try:
            s = os.lstat(path)
            if re.fullmatch(r"guard-range-[a-z0-9_]{8}", name) and stat.S_ISDIR(s.st_mode) and s.st_uid == os.getuid() and time.time() - s.st_mtime > 3600:
                shutil.rmtree(path, ignore_errors=True)
        except OSError:
            continue


def replay(config, path):
    binary = os.environ.get("CADENCE_HOOKS_BIN") or shutil.which("cadence-hooks", path=os.pathsep.join([os.environ.get("PATH", ""), "/opt/homebrew/bin", "/usr/local/bin", os.path.expanduser("~/.local/bin"), os.path.expanduser("~/.cargo/bin")]))
    if not binary or not os.access(binary, os.X_OK):
        say("no-guards", "cadence-hooks isn't installed on this computer.")
    wired, settings = wiring(config)
    if not wired:
        say("no-wiring", "No Cadence guard is switched on in Claude Code here.")
    real = os.path.realpath(path)
    if not real.startswith(os.path.realpath(os.path.join(config, "projects")) + os.sep) or not real.endswith(".jsonl"):
        say("no-session", "That isn't a Claude Code session.")
    try:
        found, session = old_commands(real)
    except OSError:
        say("no-session", "That session's file is gone.")
    left_out = max(0, len(found) - MAX_COMMANDS)
    found = found[left_out:]
    names = sorted({n for _, n in wired})
    out, trouble = [], 0
    sweep()
    scratch = tempfile.mkdtemp(prefix="guard-range-")
    try:
        lane = Range(binary, settings, session, scratch)
        for one in found:
            lines = [one["cmd"]] + [s.strip() for s in re.split(r"&&|\|\||[;|\n]", one["cmd"])]
            asked = sorted({n for glob, n in wired if not is_live(n) and any(glob.fullmatch(l) for l in lines)})
            hits = []
            if asked:
                try:
                    hits = lane.fire(asked, one)
                except (OSError, subprocess.SubprocessError):
                    trouble += 1
            shown = masked(one["cmd"][: MAX_SHOWN * 2])
            out.append({"id": one["id"], "cmd": shown[:MAX_SHOWN], "cut": len(one["cmd"]) > MAX_SHOWN, "folder": clean(one["cwd"]), "at": int(one["at"] * 1000), "then": one["then"], "hits": hits})
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    json.dump({
        "session": session, "commands": out, "leftOut": left_out, "trouble": trouble,
        "guards": sorted({n.split("=")[0].split("/")[1] for n in names if not is_live(n)}),
        "satOut": sorted({n.split("=")[0].split("/")[1] for n in names if is_live(n)}),
        "gone": sum(1 for f in {o["cwd"] for o in found if o["cwd"]} if not os.path.isdir(f)),
    }, sys.stdout)


def main(argv):
    config = os.path.expanduser(os.environ.get("CLAUDE_CONFIG_DIR") or "~/.claude")
    if argv[:1] == ["sessions"]:
        return sessions(config, argv[1] if len(argv) > 1 else "")
    if argv[:1] == ["replay"] and len(argv) == 2:
        return replay(config, argv[1])
    sys.exit("usage: sessions [folder] | replay <session.jsonl>")


main(sys.argv[1:])
`;
