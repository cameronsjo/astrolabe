// FORK(astrolabe-diff): the Diff and PR pane's pure parts (Linear CAM-2390). No herdr import, so
// every rule here (what a note sends, who may get it, when Merge is allowed) is tested in bun.

// Numbers each diff line once, so a frame only draws the rows on screen. From upstream's changes mod.
// Split, not matched: a pattern that starts at every character takes time by the line's length squared.
export function untab(text) {
  const parts = text.split("\t"), last = parts.pop();
  return parts.map((s) => s.padEnd(s.length - s.length % 4 + 4)).join("") + last;
}
export function diffRows(lines) {
  let old = 0, next = 0;
  return lines.map((line) => {
    const match = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(line);
    if (match) { old = +match[1]; next = +match[2]; return { kind: "@", text: line }; }
    const kind = line[0];
    if (kind === "-") return { kind, side: "old", number: old++, text: untab(line.slice(1)) || " " };
    if (kind === "+") return { kind, side: "new", number: next++, text: untab(line.slice(1)) || " " };
    if (kind === " ") { old++; return { kind, side: "new", number: next++, text: untab(line.slice(1)) || " " }; }
    return { kind: "", text: line };
  });
}

// Git may not reach a remote. Reading an object a checkout lacks makes git fetch it from a
// "promisor" remote (a partial clone, or config alone: `remote.<name>.promisor`), and that fetch
// obeys the repo's config (`core.sshCommand`, `http.<url>.proxy`, `ext::` URLs), which an agent can
// write. A command-line `-c` beats the repo's config for the same key, and a protocol's own key
// beats `protocol.allow`, so each protocol git ships a transport for is named. An empty
// `credential.helper` drops every helper the config named (a proxy's credentials are asked for
// before any connection). A protocol git doesn't ship needs a `git-remote-<name>` on PATH; the
// config check (configRefusal) refuses a repo that names one. Herdr's `exec` sets no environment,
// so `GIT_NO_LAZY_FETCH` can't be used, and `--no-lazy-fetch` needs git 2.44.
export const NO_FETCH = ["-c", "protocol.allow=never",
  ...["file", "git", "ssh", "http", "https", "ftp", "ftps", "ext", "fd"].flatMap((p) => ["-c", `protocol.${p}.allow=never`]),
  "-c", "credential.helper="];

// The config keys configRefusal reads, for `git config --show-scope --get-regexp`.
export const RISKY_CONFIG = "^(extensions\\.partialclone|remote\\..*\\.(promisor|partialclonefilter)|remote\\..*\\.vcs|protocol\\..*\\.allow)$";
// Why this repo's config is refused, or null. Input is `git config -z --show-scope --get-regexp`:
// "<scope>\0<key>\n<value>\0" per entry (no "\n<value>" for a key with no value); a subsection
// name may hold spaces. A partial-clone or remote-helper key refuses whatever its value: a
// partial clone fetches missing objects on demand, and `remote.<n>.vcs` picks a helper NO_FETCH
// may not name. A `protocol.<name>.allow` the repo's own config sets (not the person's global or
// system one) refuses unless it is `never`.
export function configRefusal(stdout) {
  const parts = String(stdout ?? "").split("\0");
  for (let i = 0; i + 1 < parts.length; i += 2) {
    const scope = parts[i], entry = parts[i + 1], nl = entry.indexOf("\n");
    const key = (nl < 0 ? entry : entry.slice(0, nl)).toLowerCase(), value = nl < 0 ? "" : entry.slice(nl + 1).trim();
    if (key === "extensions.partialclone" || /^remote\..*\.(promisor|partialclonefilter)$/.test(key)) return "This checkout is set up as a partial clone, which fetches missing files on demand. The pane doesn't read partial clones";
    if (/^remote\..*\.vcs$/.test(key)) return "This repo's git config names a remote helper (remote.<name>.vcs). The pane doesn't read it";
    if (/^protocol\..*\.allow$/.test(key) && scope !== "global" && scope !== "system" && value.toLowerCase() !== "never") return "This repo's own git config allows a network protocol (protocol.<name>.allow). The pane doesn't read it";
  }
  return null;
}

// A git C-quoted path ("caf\303\251 \"x\"") as text; anything else unchanged.
export function unquotePath(s) {
  if (!s.startsWith('"') || !s.endsWith('"') || s.length < 2) return s;
  // Built as percent-encoded UTF-8, then decoded (the mod runtime has no TextDecoder).
  const esc = { n: 10, t: 9, r: 13, a: 7, b: 8, f: 12, v: 11, "\\": 92, '"': 34 };
  const hex = (n) => "%" + n.toString(16).padStart(2, "0");
  const chars = Array.from(s.slice(1, -1));
  let out = "";
  for (let i = 0; i < chars.length; i++) {
    const c = chars[i];
    if (c !== "\\") { out += encodeURIComponent(c); continue; }
    const n = chars[i + 1] ?? "";
    if (/[0-7]/.test(n)) { out += hex(parseInt(chars.slice(i + 1, i + 4).join(""), 8) & 255); i += 3; }
    else { out += n in esc ? hex(esc[n]) : encodeURIComponent(n); i += 1; }
  }
  try { return decodeURIComponent(out); } catch { return s; }
}

// One file's path in a unified diff section: the new side, else the old (a deleted file), else
// the rename target, else the `diff --git a/X b/X` header split in half.
function sectionPath(head) {
  // git ends an unquoted path that holds a space with a tab, so the name's end is clear.
  const side = (prefix, l) => { const raw = l.slice(4), v = unquotePath(raw.startsWith('"') ? raw : raw.replace(/\t$/, "")); return v.startsWith(prefix) ? v.slice(2) : null; };
  const plus = head.find((l) => l.startsWith("+++ ")), minus = head.find((l) => l.startsWith("--- "));
  if (plus && plus !== "+++ /dev/null") return side("b/", plus);
  if (minus && minus !== "--- /dev/null") return side("a/", minus);
  const to = head.find((l) => l.startsWith("rename to ") || l.startsWith("copy to "));
  if (to) return unquotePath(to.slice(to.indexOf(" to ") + 4));
  const first = head[0].slice("diff --git ".length);
  if (first.startsWith('"')) { const m = /^"(?:[^"\\]|\\.)*" ("(?:[^"\\]|\\.)*")$/.exec(first); return m ? unquotePath(m[1]).slice(2) : null; }
  const half = (first.length - 1) / 2;
  return Number.isInteger(half) && first.slice(half + 1).startsWith("b/") ? first.slice(half + 3) : null;
}

// Hunks whose line counts match their `@@ -a,b +c,d @@` headers; false for a hunk cut short or
// run long (a diff truncated in transit), or text before the first hunk.
export function hunksWhole(hunks) {
  let old = 0, nu = 0;
  for (const l of hunks) {
    const m = /^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@/.exec(l);
    if (m) { if (old || nu) return false; old = m[1] === undefined ? 1 : +m[1]; nu = m[2] === undefined ? 1 : +m[2]; continue; }
    if (l.startsWith("\\")) continue;
    if (l[0] === "-" && old) old--;
    else if (l[0] === "+" && nu) nu--;
    else if (l[0] === " " && old && nu) { old--; nu--; }
    else return false;
  }
  return old === 0 && nu === 0;
}

// GitHub's unified diff for a compare (base...head), per file: { path, add, del, binary, lines },
// `lines` being what the pane draws: the header lines that say what changed, then the hunks.
// `lines` is empty when the pane can't draw the file faithfully (an unknown path, a hunk whose
// counts don't add up). Sections with the same path (git writes a type change, such as a file
// becoming a symlink or a submodule, as a deletion and an addition) are one entry.
export function parseUnified(text) {
  const files = [], byPath = new Map();
  let cur = null;
  const flush = () => {
    if (!cur) return;
    const start = cur.all.findIndex((l) => l.startsWith("@@")), head = start < 0 ? cur.all : cur.all.slice(0, start), hunks = start < 0 ? [] : cur.all.slice(start);
    const path = sectionPath(head), ok = path !== null && hunksWhole(hunks);
    const add = hunks.filter((l) => l[0] === "+").length, del = hunks.filter((l) => l[0] === "-").length;
    const binary = head.some((l) => l.startsWith("Binary files ") || l.startsWith("GIT binary patch"));
    const lines = ok ? [...headerLines(head), ...hunks] : [];
    const same = path !== null ? byPath.get(path) : undefined;
    if (same) {
      same.add += add; same.del += del; same.binary ||= binary;
      same.lines = same.lines.length && lines.length ? [...same.lines, ...lines] : [];
    } else {
      const f = { path: path ?? visible(head[0]), add, del, binary, lines };
      files.push(f);
      if (path !== null) byPath.set(path, f);
    }
    cur = null;
  };
  for (const line of String(text ?? "").replace(/\n$/, "").split("\n")) {
    if (line.startsWith("diff --git ")) { flush(); cur = { all: [line] }; } else if (cur) cur.all.push(line);
  }
  flush();
  return files;
}

// A file diff with no hunk (a mode change, an empty file, a submodule): the header lines that say
// what changed. Empty when git said nothing this pane knows how to draw.
export const headerLines = (lines) => lines.filter((l) => /^(old mode|new mode|new file mode|deleted file mode|similarity index|rename from|rename to|copy from|copy to|Binary files|Submodule |Subproject commit)/.test(l));

// `git diff --numstat -z --no-renames`: "add\tdel\tpath\0" per file; "-" counts mean binary.
export function parseNumstat(stdout) {
  const files = [];
  for (const entry of (stdout ?? "").split("\0")) {
    const [a, d, ...parts] = entry.split("\t");
    if (!parts.length) continue;
    files.push({ path: parts.join("\t"), add: Number(a) || 0, del: Number(d) || 0, binary: a === "-" });
  }
  return files;
}

// One word for a PR's checks. A cancelled or timed-out run counts as failing, as the merge gate reads it.
const RED = new Set(["FAILURE", "CANCELLED", "TIMED_OUT", "ACTION_REQUIRED", "ERROR", "STARTUP_FAILURE", "STALE"]);
const GREEN = new Set(["SUCCESS", "NEUTRAL", "SKIPPED"]);
export function checksState(rollup) {
  if (!Array.isArray(rollup) || !rollup.length) return "none";
  let pending = false;
  for (const c of rollup) {
    const word = String(c?.conclusion || c?.state || "").toUpperCase();
    if (RED.has(word)) return "failing";
    if (!GREEN.has(word) || (c?.status && c.status !== "COMPLETED")) pending = true;
  }
  return pending ? "pending" : "green";
}

// `gh pr view --json ...` into what the pane draws. Anything missing reads as not mergeable.
export function parsePr(raw) {
  const j = typeof raw === "string" ? JSON.parse(raw) : raw;
  if (!j || typeof j.number !== "number") return null;
  return {
    number: j.number, title: String(j.title ?? ""), url: String(j.url ?? ""),
    // A PR from a fork: its head branch name says nothing about a local branch. Unknown counts as
    // from a fork, so no local agent is taken for its owner.
    crossRepo: j.isCrossRepository !== false,
    head: String(j.headRefName ?? ""), base: String(j.baseRefName ?? ""),
    headOid: String(j.headRefOid ?? ""), baseOid: String(j.baseRefOid ?? ""),
    state: String(j.state ?? ""), draft: j.isDraft === true, mergeable: String(j.mergeable ?? ""),
    checks: checksState(j.statusCheckRollup),
    changedFiles: Number.isInteger(j.changedFiles) ? j.changedFiles : null,
    additions: Number.isInteger(j.additions) ? j.additions : null, deletions: Number.isInteger(j.deletions) ? j.deletions : null,
  };
}
export const PR_FIELDS = "number,title,url,isCrossRepository,headRefName,baseRefName,headRefOid,baseRefOid,state,isDraft,mergeable,statusCheckRollup,changedFiles,additions,deletions";

const CHECK_WORDS = { green: "checks green", failing: "checks failing", pending: "checks running", none: "no checks" };
// `repo` (owner/name), when given, leads: it is the repo Merge acts on, and the repo's own config
// (origin's URL, insteadOf) picks it, so the person must see it.
export function subtitle(pr, branch, base, repo) {
  const where = repo ? `${visible(repo)} · ` : "";
  if (pr) {
    const state = pr.state === "MERGED" ? "merged" : pr.state === "CLOSED" ? "closed" : pr.draft ? "draft" : CHECK_WORDS[pr.checks];
    return `${where}${visible(pr.head)} → ${visible(pr.base)} · ${state}`;
  }
  return branch ? `${where}${visible(branch)} → ${visible(base) || "?"} · no PR yet` : "";
}
// The pane's top row has little room, and the branch Merge goes into comes after this one.
export const shortBranch = (name) => typeof name === "string" && [...name].length > 24 ? `${[...name].slice(0, 12).join("")}…${[...name].slice(-11).join("")}` : name;
export const title = (pr, branch) => pr ? `PR ${pr.number} · ${visible(pr.title).slice(0, 300)}` : visible(branch) || "Changes";

// Why Merge is off, or null. Merge also binds to the head this pane showed (--match-head-commit).
export function mergeBlock(pr) {
  if (!pr) return "No PR for this branch";
  if (pr.state === "MERGED") return "Already merged";
  if (pr.state !== "OPEN") return "The PR is closed";
  if (pr.draft) return "The PR is a draft";
  if (pr.checks === "failing") return "Checks are failing";
  if (pr.checks === "pending") return "Checks are still running";
  if (pr.checks === "none") return "No checks ran on this PR";
  if (pr.mergeable === "CONFLICTING") return "The PR has conflicts";
  if (pr.mergeable !== "MERGEABLE") return "GitHub hasn't said the PR can merge yet";
  if (!/^[0-9a-f]{40}$/.test(pr.headOid)) return "No head commit to bind the merge to";
  return null;
}

// Only a github.com PR page opens: the address comes from gh, which reads the repo's remote.
export const githubUrl = (url) => /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+$/.test(url ?? "") ? url : null;

// owner/name from a remote address (https or ssh), or null.
// The host must be github.com exactly: https://, ssh:// or scp-style user@github.com:owner/name.
export function remoteRepo(url) {
  const m = /^(?:https:\/\/(?:[^@/\s]+@)?github\.com(?::443)?\/|ssh:\/\/(?:[^@/\s]+@)?github\.com(?::\d+)?\/|(?:[\w.-]+@)?github\.com:)([\w.-]+)\/([\w.-]+?)(?:\.git)?\/?$/.exec((url ?? "").trim());
  return m ? `${m[1]}/${m[2]}` : null;
}

// The agents that may own a branch, each with its pane's folder: an agent whose pane has that
// branch checked out, in a folder inside this repo, on the same machine (a remote address is "vps/t7").
function onBranch(agents, panes, branch, root, on) {
  if (!branch || !root) return [];
  const inRepo = (cwd) => typeof cwd === "string" && (cwd === root || cwd.startsWith(root.endsWith("/") ? root : root + "/"));
  const here = (a) => on ? String(a.address).startsWith(`${on}/`) : !String(a.address).includes("/");
  return (agents ?? []).flatMap((a) => {
    const p = here(a) ? (panes ?? []).find((p) => p.pane === a.pane && p.branch === branch && inRepo(p.cwd)) : null;
    return p ? [{ agent: a, cwd: p.cwd }] : [];
  });
}
// The folders whose git root decides which of those agents count (ownerAgent's `rootOf`).
export const ownerFolders = (agents, panes, branch, root, on) => [...new Set(onBranch(agents, panes, branch, root, on).map((c) => c.cwd))];

// The agent that owns a branch: one of those, in this tab first, whose folder's git root (the top
// of the repo at its cwd) is this repo's root. A folder inside the repo can be a nested repo with a
// branch of the same name: its agent is other work (CAM-2644). `rootOf(cwd)` gives that folder's
// git root, null when it has none or couldn't be read, undefined when not looked up yet; an
// unknown root counts, so the caller that sends maps unknown to null first.
export function ownerAgent(agents, panes, branch, tab, root, on, rootOf = () => undefined) {
  const owners = onBranch(agents, panes, branch, root, on).filter((c) => { const r = rootOf(c.cwd); return r === undefined || r === root; }).map((c) => c.agent);
  return owners.find((a) => a.tab === tab) ?? owners[0] ?? null;
}

const agentName = (a) => a?.pane_name || a?.tab_name || a?.program?.name || "the agent";

// Why a note can't go to this agent now, or null. A note is pasted and then Enter is pressed
// (`hc send`), so it goes only to an agent sitting at its own prompt, and has sat there for
// SETTLED ms: a blocked agent shows a question or an approval, and that Enter would answer it.
// The wait covers a prompt that appears a moment before the agent reports it.
export const SETTLED = 3000;
export function sendBlock(agent, now = Date.now()) {
  if (!agent) return "No agent here has this branch checked out";
  if (agent.status === "blocked") return `${agentName(agent)} is waiting on you. Answer it in its pane first`;
  if (agent.status === "working") return `${agentName(agent)} is working. Send when it stops`;
  if (agent.status !== "idle" && agent.status !== "done") return `${agentName(agent)} isn't at its prompt`;
  if (typeof agent.since !== "number") return `${agentName(agent)} doesn't say how long it has been waiting`;
  if (now - agent.since < SETTLED) return `${agentName(agent)} just stopped. Send in a moment`;
  return null;
}
export { agentName };

// Characters that draw as nothing or reorder text, by class so none is missed: controls (Cc),
// format characters (Cf: zero-width, direction marks, tags), lone surrogates, line and paragraph
// separators, then the Default_Ignorable code points outside those classes (the Hangul fillers,
// valid in a JS identifier; variation selectors; the combining grapheme joiner) and the braille
// blank, private-use and unassigned code points (a font may draw them as nothing), the Khitan
// filler and the null notehead. The test checks every Default_Ignorable code point is caught.
const HIDDEN = /[\p{Cc}\p{Cf}\p{Cs}\p{Co}\p{Cn}\p{Zl}\p{Zp}\u{16fe4}\u{1d159}\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u2065\u2800\u3164\ufe00-\ufe0f\uffa0\ufff0-\ufff8\u{e0000}-\u{e0fff}]/gu;

// At most how many columns one character takes. Only printable ASCII and Latin-1, which every
// monospace font has, are sure to take one; anything else may come from a fallback font, at
// any width (a math operator or a spacing mark can draw over two columns, U+FDFD many), so it
// counts as 12. The row's box is sized from this, and text painted past it can't be scrolled
// to, so it must never come up short. Non-Latin text costs more, and a long line of it is cut.
const ONE = /[\u0020-\u007e\u00a0-\u00ff]+/g, PAIR = /[\ud800-\udbff][\udc00-\udfff]/g;
// Whole runs are matched, never one character at a time: these read every line of a diff, and the
// pane's script is stopped after 500 ms. ONE holds no character outside the BMP.
const runs = (text, pattern) => text.match(pattern) ?? [];
const total = (list) => list.reduce((n, s) => n + s.length, 0);
const characters = (text) => text.length - runs(text, PAIR).length;
const columns = (text) => { const n = characters(text); return 12 * n - 11 * total(runs(text, ONE)); };
// At most how many columns a line takes once its tabs are expanded.
export const displayWidth = (text) => columns(untab(String(text ?? "")));
// A line's blank columns at most, all runs together, and its ink at least: one column per
// character that isn't blank (tabs, ideographic and other spaces).
export function blanks(text) {
  const s = untab(String(text ?? "")), gaps = s.replace(/\S+/g, "");
  return { ink: characters(s) - gaps.length, blank: columns(gaps) };
}
// The widest run of blank columns in a line: enough of them pushes the rest of it out of sight.
export const blankRun = (text) => runs(untab(String(text ?? "")), /\s+/g).reduce((most, s) => Math.max(most, columns(s)), 0);

// Text that reaches a terminal as a paste, on one line. Control characters (ESC above all, which
// could end a bracketed paste and type keys) and line breaks become spaces, because a terminal
// without bracketed paste turns a line break into Enter. The length is capped.
export function clean(text, max = 2000) {
  const s = String(text ?? "").replace(HIDDEN, " ");
  return s.length > max ? s.slice(0, max) + "…" : s;
}

// Text from the repo or GitHub, for the screen: those characters drawn as visible escapes.
export const visible = (text) => String(text ?? "").replace(HIDDEN, (c) => `\\u{${c.codePointAt(0).toString(16)}}`);

// A note names the commit its line numbers belong to (`at`, a short sha, or "working tree").
const where = (n) => `${clean(n.path, 300)} ${n.side === "old" ? "removed line" : "line"} ${n.line}${n.at ? ` (at ${clean(n.at, 40)})` : ""}`;

// Every message starts with fixed words, so a note can never start with "/" or "!" (a slash
// command or a shell escape at Claude Code's prompt).
export function noteMessage(note, pr) {
  const about = pr ? ` on PR ${pr.number}` : "";
  return `Review note${about}, ${where(note)}: ${clean(note.text)}`;
}
export function fixMessage(notes, pr) {
  const about = pr ? `PR ${pr.number}` : "this branch";
  const items = notes.map((n, i) => `(${i + 1}) ${where(n)}: ${clean(n.text)}`);
  return clean(`Please fix these review notes on ${about}, then commit: ${items.join("; ")}`, MAX_MESSAGE);
}
// The notes that fit whole in one message, oldest first (at least one). The rest stay unsent.
export const MAX_MESSAGE = 8000;
export function fixBatch(notes, pr) {
  const batch = [];
  for (const n of notes) {
    if (batch.length && fixMessage([...batch, n], pr).length > MAX_MESSAGE) break;
    batch.push(n);
  }
  return batch;
}

// Review by: the commits a mode compares, always commit to commit (the work tree is never diffed:
// its filters and attributes are the repo's to set, so an agent's uncommitted work isn't shown).
// Returns { from, to, note } or { empty } when nothing is new.
export const MODES = [
  { key: "whole", label: "Whole PR" },
  { key: "since", label: "Since you looked" },
  { key: "commits", label: "One commit" },
];
export const EMPTY_TREE = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
export function rangeFor(mode, s) {
  const head = s.pr ? s.headOid : s.localHead;
  if (!head) return { empty: "No commits yet" };
  if (mode === "since") {
    if (!s.lastLook) return { from: s.mergeBase, to: head, note: "First look: this is the whole change" };
    if (s.lastLook === head) return { empty: "Nothing new since your last look" };
    if (!s.lastLookKnown) return { from: s.mergeBase, to: head, note: "Your last look is gone from the history (a force-push?): this is the whole change" };
    return { from: s.lastLook, to: head };
  }
  if (mode === "commits") {
    const c = s.commits?.[s.commitIndex ?? 0];
    if (!c) return { empty: "No commits yet" };
    return { from: c.parent || EMPTY_TREE, to: c.sha };
  }
  if (s.mergeBase === head) return { empty: s.pr ? "This PR has no commits" : "No commits on this branch yet" };
  return { from: s.mergeBase, to: head };
}

// `git log --format=%H%x00%P%x00%s` oldest first: { sha, parent, subject }.
export function parseLog(stdout) {
  return (stdout ?? "").split("\n").filter(Boolean).map((line) => {
    const [sha, parents, ...rest] = line.split("\0");
    const from = (parents ?? "").split(" ").filter(Boolean);
    return { sha, parent: from[0] ?? null, parents: from, subject: rest.join(" ") };
  }).filter((c) => /^[0-9a-f]{40}$/.test(c.sha));
}

export const lastLookKey = (repo, branch) => `astrolabe-diff.look:${repo}:${branch}`;
