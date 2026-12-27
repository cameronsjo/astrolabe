// FORK(astrolabe-xray): the scan itself, a Python 3 program with no packages. The pane runs it as
// `python3 -I -c SCAN_PY skills <folder>` (every SKILL.md in the project) and `... scan <folder> <skill>`
// (the skill as blocks, and each place elsewhere that relies on one). It only reads, and only the project.
//
// A place relies on a block in one of four ways (`how`):
//   same   another file has the same sentence, word for word.
//   copy   another file says it in other words: two sentences share NEAR of their weight, rare words
//          counting most. NEAR was set by reading the matches on a project of 460 instruction files.
//   check  a test or script holds five or more of the block's words as a string.
//   link   another file names this skill, or one heading of it (`name` § Heading, SKILL.md#heading).
// Only files that steer an agent are compared: skills, agents, commands, rules, hooks, CLAUDE.md,
// AGENTS.md and READMEs. Generated files, archives, plans and changelogs are left out.
//
// Kept as text because mods hold no programs; scripts/fork/astrolabe-xray.test.ts runs it.
// No backtick and no dollar-brace in it: both would end or change the JavaScript string.
export const SCAN_PY = String.raw`import io
import json
import math
import os
import re
import stat
import sys
from collections import Counter, defaultdict

MAX_FILE = 512 * 1024
MAX_FILES = 6000
TICK = chr(96)
MAX_PLACES = 60
SKIP = set("node_modules vendor dist build target out coverage archive archived fixtures snapshots plans research catalog changes journal journals".split())
WORDS_IN = ("skills", "agents", "commands", "rules", "hooks", "output-styles")
CODE = (".py", ".sh", ".ts", ".js", ".rs", ".yml", ".yaml", ".json")
STOP = set("""a an and are as at be been but by can could did do does each for from had has have how if in into is it its
just may more most must no not of on once one only or other our out over own per say says should so some such than that
the their them then there these they this those to too under up use used uses using very via was we were what when where
which while who will with without would you your""".split())


def say(kind, text):
    json.dump({"error": kind, "says": text}, sys.stdout)
    sys.exit(0)


def read_file(path):
    try:
        s = os.lstat(path)
        if not stat.S_ISREG(s.st_mode) or s.st_size > MAX_FILE:
            return None
        with io.open(path, encoding="utf-8", newline="") as f:
            return f.read()
    except (OSError, UnicodeDecodeError):
        return None


# A file a program writes says so at its top. One that only tells an agent "do not edit files" isn't.
def generated(text):
    head = text[:600].lower()
    return "@generated" in head or ("generated" in head and ("do not edit" in head or "hand-edit" in head or "do not modify" in head))


# A folder with a .git of its own is another checkout, often a second copy of these same files.
def walk(root):
    count = 0
    for folder, dirs, files in os.walk(root):
        dirs[:] = sorted(d for d in dirs if (d not in SKIP or (os.path.basename(folder) == "skills" and d != "node_modules")) and (not d.startswith(".") or d in (".claude", ".agents", ".codex")) and not os.path.exists(os.path.join(folder, d, ".git")))
        for name in sorted(files):
            path = os.path.join(folder, name)
            if os.path.islink(path):
                continue
            count += 1
            if count > 200000:
                return
            yield path


def sort_files(root):
    words, code = [], []
    for path in walk(root):
        rel = os.path.relpath(path, root)
        parts = rel.split(os.sep)
        name = parts[-1]
        if name.endswith(".md"):
            if name in ("CLAUDE.md", "AGENTS.md", "README.md", "SKILL.md") or any(p in WORDS_IN for p in parts[:-1]):
                words.append(rel)
        elif name.endswith(CODE) and not name.endswith(("lock.json", ".min.js")):
            code.append(rel)
    return words[:MAX_FILES], code[:MAX_FILES]


# ---- a markdown file as blocks: a heading, a paragraph, a list item, a table row ----

FENCE = re.compile("^\\s*(" + TICK * 3 + "|~~~)")
ITEM = re.compile(r"^(\s*)(?:[-*+]|\d+[.)])\s+")


def split_blocks(text):
    lines, out, now, fence, front = text.split("\n"), [], None, False, False
    note = False

    def end():
        nonlocal now
        if now:
            now["text"] = "\n".join(now.pop("rows"))
            out.append(now)
        now = None

    for i, raw in enumerate(lines):
        line = raw.rstrip("\r")
        if i == 0 and line == "---":
            front = True
            continue
        if front:
            if line == "---":
                end()
                front = False
            elif re.match(r"^[A-Za-z_-]+:", line):
                end()
                now = {"kind": "field", "from": i, "to": i, "rows": [line]}
            elif now:
                now["rows"].append(line)
                now["to"] = i
            continue
        if FENCE.match(line):
            if not fence:
                end()
                now = {"kind": "code", "from": i, "to": i, "rows": [line]}
                fence = True
            else:
                now["rows"].append(line)
                now["to"] = i
                end()
                fence = False
            continue
        if fence:
            now["rows"].append(line)
            now["to"] = i
            continue
        if note:
            now["rows"].append(line)
            now["to"] = i
            if "-->" in line:
                end()
                note = False
            continue
        if not line.strip():
            end()
            continue
        if line.lstrip().startswith("<!--"):
            end()
            now = {"kind": "comment", "from": i, "to": i, "rows": [line]}
            note = "-->" not in line
            if not note:
                end()
            continue
        if re.match(r"^#{1,6}\s", line):
            end()
            out.append({"kind": "heading", "from": i, "to": i, "text": line})
            continue
        if line.lstrip().startswith("|"):
            end()
            if not re.fullmatch(r"[\s|:-]+", line):
                out.append({"kind": "row", "from": i, "to": i, "text": line})
            continue
        if ITEM.match(line):
            end()
            now = {"kind": "item", "from": i, "to": i, "rows": [line]}
            continue
        if now and now["kind"] in ("item", "text"):
            now["rows"].append(line)
            now["to"] = i
        else:
            end()
            now = {"kind": "text", "from": i, "to": i, "rows": [line]}
    end()
    return out


def unmarked(text):
    text = re.sub(r"\[([^\[\]]*)\]\([^()\n]{0,500}\)", r"\1", text)
    text = re.sub(r"^\s*(?:[-*+]|\d+[.)]|>|#+)\s+", "", text)
    text = re.sub(r"\n[ \t]*>[ \t]?", "\n", text)
    return " ".join(re.sub(r"[*_]{1,3}(?=\S)|(?<=\S)[*_]{1,3}", "", text).split())


def sentences(text):
    return [s.strip() for s in re.split(r"(?<=[.!?:;])\s+(?=[A-Z" + TICK + r"\"(*\[])|\s+\|\s+", unmarked(text)) if s.strip()]


def stem(word):
    for tail in ("ing", "edly", "ed", "es", "s", "ly"):
        if word.endswith(tail) and len(word) - len(tail) >= 4:
            return word[: -len(tail)]
    return word


def tokens(text):
    return [stem(w) for w in re.findall(r"[a-z0-9][a-z0-9_./-]*[a-z0-9]|[a-z0-9]", text.lower()) if w not in STOP]


def bare(text):
    return re.sub(r"[^a-z0-9]+", " ", unmarked(text).lower()).strip()


# As xray.js compares two sentences: case and the mark at the end aside, every sign counts ("under 80" isn't "over 80").
def loose(text):
    return text.lower().strip(" |").rstrip(".!?:;, ")


# ---- who a file is ----


def name_of(rel):
    parts = rel.split(os.sep)
    name = parts[-1]
    if not name.endswith(".md") and re.search(r"(^|[/_.-])tests?([/_.-]|$)", rel):
        return ("test", name)
    if "skills" in parts[:-1]:
        i = len(parts) - 2 - parts[:-1][::-1].index("skills")
        if len(parts) > i + 2:
            skill = parts[i + 1]
            return ("skill", skill if name == "SKILL.md" else skill + ", " + name[:-3] if name.endswith(".md") else skill + ", " + name)
    for folder, kind in (("agents", "agent"), ("commands", "command"), ("rules", "rule"), ("hooks", "hook")):
        if folder in parts[:-1]:
            return (kind, name[:-3] if name.endswith(".md") else name)
    if name in ("CLAUDE.md", "AGENTS.md"):
        return ("rule", rel)
    return ("doc", rel) if name.endswith(".md") else ("script", name)


def plugin_of(rel):
    parts = rel.split(os.sep)
    return parts[parts.index("plugins") + 1] if "plugins" in parts[:-2] else None


def field(text, key):
    m = re.match(r"---\r?\n(.*?)\r?\n---", text, re.S)
    got = re.search(r"^" + key + r":[ \t]*(.*(?:\n[ \t]+.*)*)", m.group(1), re.M) if m else None
    return " ".join(re.sub(r"^[>|][+-]?\s", "", got.group(1).strip()).strip("\"'").split()) if got else ""


def list_skills(root):
    words, _ = sort_files(root)
    out = []
    for rel in words:
        if rel.endswith(os.sep + "SKILL.md"):
            text = read_file(os.path.join(root, rel))
            if text is not None:
                out.append({"path": rel, "name": field(text, "name") or name_of(rel)[1], "plugin": plugin_of(rel), "about": field(text, "description")[:200], "lines": text.count("\n") + 1})
    json.dump({"root": root, "skills": out}, sys.stdout)


# ---- what relies on each block ----

NEAR = 0.42  # how much two sentences share, rare words counting most, before one reads as saying the other


# The front matter's version, license and the like steer nobody.
def says_something(block):
    return block["kind"] not in ("code", "comment", "heading") and (block["kind"] != "field" or block["text"].startswith("description:"))


# Sentences elsewhere that say what one here says: { block: [(score, exact, mine, theirs, their file, their block)] }
def find_twins(mine, others):
    index, units, seen = defaultdict(list), [], Counter()
    for rel, (_, theirs) in others.items():
        titles = {bare(b["text"]) for b in theirs if b["kind"] == "heading"}
        for b in theirs:
            if not says_something(b):
                continue
            for s in sentences(b["text"]):
                bag = frozenset(tokens(s))
                # A line that only names a heading is a table of contents.
                if len(bag) >= 4 and bare(s) not in titles:
                    units.append((rel, b, s, bag))
                    seen.update(bag)
    weigh = {w: math.log((len(units) + 1) / (1 + n)) for w, n in seen.items()}
    top = math.log(len(units) + 1)
    masses = [sum(weigh[w] for w in u[3]) for u in units]
    for n, u in enumerate(units):
        for w in u[3]:
            index[w].append(n)
    out = {}
    for b in mine:
        if not says_something(b):
            continue
        best = {}
        for s in sentences(b["text"]):
            bag = frozenset(tokens(s))
            if len(bag) < 4 or "\u00a7" in s:
                continue
            mass = sum(weigh.get(w, top) for w in bag)
            # Two that match share NEAR of their weight, so they share a word outside the lightest part.
            order, left, probe = sorted(bag, key=lambda w: weigh.get(w, top)), mass * NEAR * 0.999, []
            for w in order:
                left -= weigh.get(w, top)
                if left < 0:
                    probe.append(w)
            for n in {n for w in probe for n in index.get(w, ())}:
                rel, ob, said, obag = units[n]
                both = bag & obag
                if len(both) < 4:
                    continue
                shared = sum(weigh[w] for w in both)
                score = shared / (mass + masses[n] - shared)
                if score < NEAR:
                    continue
                exact = loose(s) == loose(said)
                key = (rel, ob["from"])
                if key not in best or score > best[key][0]:
                    best[key] = (score, exact, s, said, rel, ob)
        if best:
            out[b["id"]] = sorted(best.values(), key=lambda m: (not m[1], -m[0], m[4], m[5]["from"]))
    return out


def anchor(title):
    return re.sub(r"\s", "-", re.sub(r"[^\w\s-]", "", bare_title(title).lower()))


def bare_title(text):
    return unmarked(text).strip()


# Places that name this skill, or one heading of it.
def find_links(root, rel, mine, others, name):
    folder = os.path.dirname(rel)
    base = os.path.basename(folder) if os.path.basename(rel) == "SKILL.md" else os.path.splitext(os.path.basename(rel))[0]
    plugin = plugin_of(rel)
    called = [re.escape(folder + "/")] + ([re.escape(plugin + ":" + name) + r"(?![\w-])"] if plugin else [])
    near = [r"(?:\.\./)+(?:skills/)?" + re.escape(base) + "/", r"(?<![\w/-])skills/" + re.escape(base) + r"(?![\w-])", r"(?<![\w:/.-])" + TICK + "?/?" + re.escape(name) + TICK + r"?(?= skill\b)"]
    ref = re.compile("|".join(called + near))
    titles = sorted(((bare(b["text"]), b["id"]) for b in mine if b["kind"] == "heading"), key=lambda t: -len(t[0]))
    out = []
    for other, (_, theirs) in others.items():
        inside = other.startswith(folder + os.sep)
        for b in theirs:
            m = ref.search(b["text"])
            if not m and not (inside and "SKILL.md" in b["text"]):
                continue
            hits = []
            for cite in re.finditer("\u00a7\\s*(?=(.{3,160}))|SKILL\\.md#([\\w-]+)", b["text"], re.S):
                said = bare(cite.group(1) or "")
                hit = next((i for t, i in titles if t and (said == t or said.startswith(t + " "))), None) if cite.group(1) else next((x["id"] for x in mine if x["kind"] == "heading" and anchor(x["text"]) == cite.group(2)), None)
                if hit is not None and hit not in hits:
                    hits.append(hit)
            for hit in hits or ([None] if m else []):
                out.append((hit, other, b))
    return out


LITERAL = re.compile(r"\"((?:[^\"\\\n]|\\.){16,300})\"|'((?:[^'\\\n]|\\.){16,300})'")


# Tests and scripts that hold words of a block as text: they look for exactly those.
def find_checks(root, code, mine, base):
    out, seen = [], set()
    want = [(b["id"], b["text"]) for b in mine if says_something(b) or b["kind"] == "heading"]
    for rel in code:
        text = read_file(os.path.join(root, rel))
        if text is None or (base not in text and "SKILL.md" not in text) or generated(text):
            continue
        for m in LITERAL.finditer(text):
            words = (m.group(1) or m.group(2)).replace('\\"', '"').replace("\\'", "'")
            if len(words) < 20 or len(words.split()) < 5 or (rel, words) in seen:
                continue
            seen.add((rel, words))
            for i, t in want:
                if words in t or words in " ".join(t.split()):
                    line = text.count("\n", 0, m.start())
                    out.append((i, rel, line, words, text[text.rfind("\n", 0, m.start()) + 1 :].split("\n", 1)[0].rstrip("\r")))
    return out


def scan_skill(root, rel):
    path = os.path.join(root, rel)
    if not os.path.realpath(path).startswith(os.path.realpath(root) + os.sep) or not rel.endswith(".md"):
        say("no-skill", "That file isn't in this project.")
    text = read_file(path)
    if text is None:
        say("no-skill", "That skill can't be read.")
    words, code = sort_files(root)
    mine = split_blocks(text)
    for i, b in enumerate(mine):
        b["id"] = i
    others = {}
    for r in words:
        if r != rel:
            t = read_file(os.path.join(root, r))
            if t is not None and not generated(t):
                others[r] = (t, split_blocks(t))
    places, more = [], Counter()

    def add(block, how, other, first, last, said, **extra):
        kind, name = name_of(other)
        if sum(1 for p in places if p["block"] == block and p["how"] == how) >= MAX_PLACES:
            more[block] += 1
            return
        places.append(dict({"block": block, "how": how, "path": other, "from": first, "to": last, "text": said, "kind": kind, "who": name}, **extra))

    for block, found in find_twins(mine, others).items():
        for score, exact, s, said, other, b in found:
            add(block, "same" if exact else "copy", other, b["from"], b["to"], b["text"], part=b["kind"], mine=s, quote=said, score=round(score, 2))
    name = field(text, "name") or os.path.basename(os.path.dirname(rel))
    title = next((b["id"] for b in mine if b["kind"] == "field" and b["text"].startswith("name:")), 0)
    taken = {(p["block"], p["path"], p["from"]) for p in places}
    for hit, other, b in find_links(root, rel, mine, others, name):
        block = title if hit is None else hit
        if (block, other, b["from"]) not in taken:
            add(block, "link", other, b["from"], b["to"], b["text"], quote=unmarked(b["text"])[:300])
    base = os.path.basename(os.path.dirname(rel)) if rel.endswith("SKILL.md") else os.path.basename(rel)
    for i, other, line, said, whole in find_checks(root, code, mine, base):
        add(i, "check", other, line, line, whole, quote=said)
    json.dump({"path": rel, "name": name, "text": text, "blocks": mine, "places": places, "more": more, "files": len(others) + 1}, sys.stdout)


def main(argv):
    if len(argv) >= 2 and argv[0] == "skills":
        return list_skills(argv[1])
    if len(argv) == 3 and argv[0] == "scan":
        return scan_skill(argv[1], argv[2])
    sys.exit("usage: skills <folder> | scan <folder> <skill>")


main(sys.argv[1:])
`;
