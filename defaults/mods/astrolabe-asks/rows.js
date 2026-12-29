// FORK(astrolabe-asks): the Asks panel's rows (Linear CAM-2359). Pure: no herdr import, so
// scripts/astrolabe-asks.test.ts runs every function here on plain fixtures. main.js polls
// `forgectl attention list --json`, keeps what parseAttention returns, and draws it.
//
// The panel is the one attention inbox (Linear CAM-2797): the relay's approvals and forms, the
// agents waiting on a prompt (as the background needs-you copy counted them), ready PRs, staged
// scripts and desk asks. Its count is inboxCount, only what something is stopped on (never a ready
// PR or a staged script), and the needs-you copy's pendingCount, which
// the tab bar, the Dock badge and the sidebar draw, is the same sum over the same lists.
// forgectl's own blocked-worker rows are left out: the agents list already names those.

import { age, ago } from "./times.js";

// What a row of each forgectl kind becomes.
const KINDS = {
  pr: "pr",
  desk: "script",
  ask: "other",
};

// A row this old folds away with the optional ones: nobody was waiting on it.
export const OLD_MS = 14 * 24 * 3600 * 1000;
// forgectl's buckets that can wait: they fold too.
const CAN_WAIT = new Set(["optional", "coming"]);

// After this long away, the panel opens with a Since you left section.
export const AWAY_MS = 15 * 60 * 1000;

const KEY = /^[0-9a-f]{16}$/;
// owner/repo#n, as GitHub allows them: forgectl checks the sweep's PR entries, and this
// checks again before a row becomes a URL.
const PR_TAG = /^([A-Za-z0-9](?:[A-Za-z0-9-]{0,38}))\/([A-Za-z0-9._-]{1,100})#([1-9][0-9]{0,8})$/;
const DESK_NAME = /^[0-9]{2,}-[A-Za-z0-9._-]{1,120}$/;
const PANE = /^[A-Za-z0-9_-]{1,64}$/;

// One line, no control, format (bidi, zero-width, tag) or filler characters, at most `max`
// characters. forgectl already cleans its text; this keeps a bad or older forgectl, or a
// value another mod wrote to shared state, from drawing raw bytes.
const UNSAFE = /[\p{Cc}\p{Cf}\p{Cs}\u00ad\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u2800\u3164\uffa0\u2028\u2029\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/gu;
export function clean(text, max = 200) {
  const s = String(text ?? "").replace(UNSAFE, " ").replace(/\s+/g, " ").trim();
  const chars = Array.from(s);
  return chars.length > max ? chars.slice(0, max - 1).join("") + "…" : s;
}

// A PR tag as { owner, repo, n, url }, or null when it isn't one.
export function prTarget(tag) {
  const m = PR_TAG.exec(String(tag ?? ""));
  if (!m || m[2] === "." || m[2] === "..") return null;
  return { owner: m[1], repo: m[2], n: Number(m[3]), url: `https://github.com/${m[1]}/${m[2]}/pull/${m[3]}` };
}

// Where a PR row opens the Diff pane: beside a terminal whose folder is named like the PR's repo
// (the focused one first). The pane is told the repo and number, so its Whole PR view and Merge
// come from GitHub. The pane refuses a folder whose origin names another owner's repo of that name.
// Null when no terminal on screen fits: the row opens a browser tab instead.
export function prPane(open, panes, spaces) {
  const m = open?.kind === "pr" ? /^[^/]+\/(.+)$/.exec(String(open.repo ?? "")) : null;
  if (!m || !Number.isInteger(open.n)) return null;
  const want = m[1].toLowerCase();
  const fits = (Array.isArray(panes) ? panes : []).filter((p) => p?.terminal && typeof p.cwd === "string" && p.cwd.replace(/[\\/]+$/, "").split(/[\\/]/).pop().toLowerCase() === want);
  const list = Array.isArray(spaces) ? spaces : [];
  const shownTab = list.find((s) => s?.active)?.tabs?.find?.((t) => t?.active)?.id;
  // Only a terminal on screen: a split in a hidden tab would look like the click did nothing.
  const pane = fits.find((p) => p.focused) ?? fits.find((p) => p.tab === shownTab);
  if (!pane) return null;
  // The pane's machine comes from its space; with no space found (a machine still loading), git
  // would run here on another machine's path, so the browser tab is used instead.
  const space = list.find((s) => Array.isArray(s?.tabs) && s.tabs.some((t) => t?.id === pane.tab));
  if (!space) return null;
  return { direction: "right", pane: pane.pane, mod: "astrolabe-diff", props: { bare: true, folder: pane.cwd, on: space.machine ?? null, pr: open.n, repo: open.repo } };
}

// A desk item name without its queue number: "17-rotate-token.sh" → "rotate-token.sh".
export function scriptName(tag) {
  const s = String(tag ?? "");
  return DESK_NAME.test(s) ? s.replace(/^[0-9]+-/, "") : clean(s, 80);
}

// The source states forgectl reports that mean "could not read it".
const DOWN = new Set(["error", "malformed", "unavailable"]);

// What the panel says about a source that could not be read, one quiet line each.
// `sources`: forgectl's `sources` object, or null when forgectl itself did not answer.
// `failure`: why forgectl did not answer, when it did not.
export function sourceNotes(sources, failure, now = Date.now()) {
  const notes = [];
  if (!sources) {
    notes.push(`forgectl could not be read (${failure || "it did not answer"}); any rows shown are from its last answer.`);
  } else {
    if (DOWN.has(sources.desk)) notes.push("Scripts are not listed: the desk could not be read.");
    if (DOWN.has(sources.sweep)) notes.push("PRs are not listed: the last sweep could not be read.");
    if (DOWN.has(sources.asks)) notes.push("Desk asks are not listed: the asks log could not be read.");
    if (sources.asks === "remote") notes.push("Desk asks live on another machine and are not listed here.");
    const at = Date.parse(sources.sweepGeneratedAt ?? "");
    if (sources.sweep === "ok" && Number.isFinite(at) && now - at > 24 * 3600 * 1000) {
      notes.push(`PRs are from a sweep ${ago(at, now)}.`);
    }
  }
  // The Factory's orders have no source yet (Linear CAM-2364): like everything unbuilt, the
  // panel says nothing about them rather than carry a standing "not connected" line.
  return notes;
}

// One forgectl row as a panel row, or null when it doesn't belong here or is malformed.
// → { key, kind, group, label, title, detail, at, open }, and a question's { blocking, canWait }
//   open: { kind: "pr", url, repo, n } | { kind: "script", name } | { kind: "ask", id } | { kind: "pane", pane } | { kind: "desk" }
export function toAsk(row) {
  if (!row || typeof row !== "object" || !Object.hasOwn(KINDS, row.kind)) return null;
  const group = KINDS[row.kind];
  if (!group || !KEY.test(String(row.key ?? ""))) return null;
  const at = Date.parse(row.at ?? "");
  const base = { key: row.key, kind: row.kind, group, at: Number.isFinite(at) ? at : null };
  if (row.kind === "pr") {
    const pr = prTarget(row.tag);
    if (!pr) return null;
    // The repository is always named: a sweep entry is a claim any session can write, so the
    // person sees which repository the link goes to before opening it.
    const by = clean(row.worker, 40);
    return { ...base, label: "Pull request", title: `#${pr.n} review is clean`, detail: `${pr.owner}/${pr.repo}${by ? ` · from ${by}` : ""}`, open: { kind: "pr", url: pr.url, repo: `${pr.owner}/${pr.repo}`, n: pr.n } };
  }
  if (row.kind === "desk") {
    if (!DESK_NAME.test(String(row.tag ?? ""))) return null;
    const from = clean(row.worker, 40);
    return { ...base, label: "Script", title: scriptName(row.tag), detail: `${from ? `from ${from}` : clean(row.text, 80) || "staged"} · runs in the desk`, worker: from, open: { kind: "script", name: row.tag } };
  }
  // A desk ask is answered in its row (FORK(ask-answer)): its text is whatever the asker wrote, and
  // forgectl's pane for it is the asker's claim, so it never moves focus (a focused permission
  // prompt takes the next Enter). With no usable id the row opens `forgectl desk ui` instead.
  if (row.kind === "ask") {
    const id = askId(row.tag);
    const when = Object.hasOwn(BUCKETS, String(row.bucket)) ? BUCKETS[row.bucket] : clean(row.bucket, 12);
    const detail = [when, id ? "" : "answer in the desk"].filter(Boolean).join(" · ");
    return { ...base, blocking: row.bucket === "now", canWait: CAN_WAIT.has(row.bucket), label: "Question", title: clean(row.text, 120) || "An ask", detail, open: id ? { kind: "ask", id } : { kind: "desk", asks: true } };
  }
  return null;
}

// forgectl's stdout as { raw, sources }, or null when it isn't the JSON forgectl prints.
// `raw`: forgectl's own rows, kept as they came (shared state holds these, and every reader
// derives panel rows with asksFrom, so a link is always rebuilt from its tag).
export function parseAttention(stdout) {
  let parsed;
  try {
    parsed = JSON.parse(String(stdout ?? ""));
  } catch {
    return null;
  }
  if (!parsed || typeof parsed !== "object" || !Array.isArray(parsed.rows)) return null;
  const raw = parsed.rows.filter((r) => toAsk(r) !== null);
  const s = parsed.sources && typeof parsed.sources === "object" ? parsed.sources : {};
  const word = (v) => (typeof v === "string" ? v : "");
  const sources = { desk: word(s.desk), asks: word(s.asks), sweep: word(s.sweep), sweepGeneratedAt: word(s.sweepGeneratedAt) };
  return { raw, sources };
}

// forgectl rows as panel rows, one per key.
export function asksFrom(raw) {
  const seen = new Set();
  const rows = [];
  for (const r of Array.isArray(raw) ? raw : []) {
    const a = toAsk(r);
    if (!a || seen.has(a.key)) continue;
    seen.add(a.key);
    rows.push(a);
  }
  return rows;
}

// Whether the rows are the whole story: forgectl answered and every source it lists PRs and
// scripts from was read. Only then may an empty list say "all clear".
// An allowlist: a status this code doesn't know (an older forgectl that omits one) is not a
// full read. `remote` asks are not listed here, and the panel says so.
const READ = new Set(["ok", "absent"]);
export function complete(data) {
  if (!data || data.failure || !data.sources) return false;
  const s = data.sources;
  return READ.has(s.desk) && READ.has(s.sweep) && (READ.has(s.asks) || s.asks === "remote");
}

// forgectl's rows in the order they matter: `blocking` (a question its asker needs now), `yours`
// (the rest), each oldest first, and `later`, which folds into one line and counts nowhere: what
// its asker called optional or coming up, and a script or question older than OLD_MS. A question
// needed now never folds, however old: something is stopped on it. Neither does a ready PR: its
// `at` is when forgectl last swept, never how long the PR has waited.
// debt: a snoozed question's `at` is when it was asked, so one snoozed past OLD_MS comes back
// folded; measure from the snooze once forgectl sends it (cameronsjo/forgectl#1765).
const NEVER_OLD = new Set(["pr"]);
export function arrange(rows, now = Date.now()) {
  const out = { blocking: [], yours: [], later: [] };
  for (const r of Array.isArray(rows) ? rows : []) {
    const old = Number.isFinite(r?.at) && now - r.at > OLD_MS;
    if (r?.blocking) out.blocking.push(r);
    // A folded row says how long it has been there.
    else if (r?.canWait || (old && !NEVER_OLD.has(r?.kind))) out.later.push({ ...r, detail: [r.detail, Number.isFinite(r.at) ? ageLabel(now - r.at) : ""].filter(Boolean).join(" · ") });
    else out.yours.push(r);
  }
  const at = (r) => (Number.isFinite(r.at) ? r.at : Infinity);
  for (const list of Object.values(out)) list.sort((a, b) => (at(a) === at(b) ? 0 : at(a) - at(b)));
  return out;
}

// How many of forgectl's rows count in "Needs you": only what something is stopped on (Cameron,
// 2026-12-22: the number means a session is waiting on me now). The rest are listed, not counted.
export function countRows(raw, now = Date.now()) {
  return arrange(asksFrom(raw), now).blocking.length;
}

// How many of forgectl's rows the panel lists above its folded line, counted or not: the jump
// opens the panel for any of them.
export function listedRows(raw, now = Date.now()) {
  const { blocking, yours } = arrange(asksFrom(raw), now);
  return blocking.length + yours.length;
}

// The sidebar row's words for what is listed but not counted: "10 can wait", or "" for none.
export function restLine(n) {
  return n > 0 ? `${n} can wait` : "";
}

// The folded line: "9 optional, 3 over 2 weeks old".
export function laterLine(later) {
  const list = Array.isArray(later) ? later : [];
  const wait = list.filter((r) => r?.canWait).length;
  const old = list.length - wait;
  return [wait ? `${wait} optional` : "", old ? `${old} over 2 weeks old` : ""].filter(Boolean).join(", ");
}

// The verb on a row's button: the outcome the click leads to, never a bare "Open". Every row
// has one (CAM-2797).
const PANE_VERBS = { permission: "Review", auth: "Sign in", error: "Go to" };
export function rowVerb(row) {
  const o = row?.open;
  if (o?.kind === "pr") return "Review diff";
  if (o?.kind === "script") return "Read and run";
  if (o?.kind === "ask") return "Answer";
  if (o?.kind === "desk") return "Answer";
  if (o?.kind === "pane" || row?.kind === "agent") return PANE_VERBS[row?.reason] ?? "Answer";
  return "Go to";
}

// The desk dashboard in a new terminal tab: where a staged script is run, by the person, in a
// terminal (forgectl ADR-0016). Fixed argv; nothing from the item reaches it.
export const DESK_TAB = { name: "Desk", argv: ["forgectl", "desk"] };
// Questions are answered in `desk ui`: the dashboard above lists scripts only, never an ask.
export const ASKS_TAB = { name: "Desk asks", argv: ["forgectl", "desk", "ui"] };

// tab.new's args for the desk tab, in a space on this computer (the desk lives where forgectl
// was read): the active space when it is local, else the first local one; null with none.
// A tab.new with no space would follow the active space, which can be another machine's.
export function deskTab(spaces, tab = DESK_TAB) {
  const list = Array.isArray(spaces) ? spaces : [];
  const local = (s) => s && typeof s.id === "string" && s.machine == null;
  const space = list.find((s) => local(s) && s.active) ?? list.find(local);
  return space ? { ...tab, space: space.id } : null;
}

// The name an agent goes by in the recap: its pane's name, else its tab's, else its title.
export function agentName(a) {
  return clean(a?.pane_name, 40) || clean(a?.tab_name, 40) || clean(a?.title, 40) || clean(a?.program?.name, 40) || "agent";
}

// What each agent looked like when the person left: address → seq and status.
export function snapshot(agents) {
  const out = {};
  for (const a of Array.isArray(agents) ? agents : []) {
    if (a && typeof a.address === "string") out[a.address] = { seq: a.seq ?? 0, status: a.status ?? "", name: agentName(a), mark: markOf(a) };
  }
  return out;
}

const minutes = (ms) => Math.max(1, Math.round(ms / 60000));

// The Since you left lines: one per agent whose state changed while the person was away,
// blocked first. `before`: snapshot() when they left. → [{ address, pane, name, status, text, wait, go }]
// What a blocked agent asked for, from agents()'s `reason` (cameronsjo/herdr-app#16): the
// words the design uses where the reason is known, the agent's own attention line (cleaned)
// where it gave one.
const ASKED = { permission: "Asked to run a command.", question: "Asked you a question.", auth: "Asked you to sign in.", error: "Hit an error." };
export function askedFor(a) {
  if (a?.reason === "attention") {
    const own = clean(a.attention, 70);
    if (own) return /[.?!]$/.test(own) ? own : `${own}.`;
  }
  return ASKED[a?.reason] ?? "Asked for you.";
}

// A program's letter mark and its theme color: Claude Code C, Codex X, pi P, else the first
// letter of its name on a neutral mark (as the first-open view draws it).
const MARKS = { claude: ["C", "ansi13"], codex: ["X", "ansi6"], pi: ["P", "ansi14"] };
const MARK_COLORS = new Set(["ansi13", "ansi6", "ansi14"]);
export function markOf(a) {
  const m = MARKS[String(a?.program?.key ?? a?.app ?? "").toLowerCase()];
  if (m) return { letter: m[0], color: m[1] };
  const first = Array.from(clean(a?.program?.name ?? a?.app ?? "", 20))[0];
  return { letter: first && /\p{L}|\p{N}/u.test(first) ? first.toUpperCase() : "?", color: null };
}

export function recapLines(before, agents, now = Date.now(), crashed = null) {
  const was = before && typeof before === "object" ? before : {};
  const lines = [];
  for (const a of Array.isArray(agents) ? agents : []) {
    if (!a || typeof a.address !== "string") continue;
    const prev = was[a.address];
    if (prev && prev.seq === (a.seq ?? 0) && prev.status === a.status) continue;
    const since = Number.isFinite(a.since) ? a.since : null;
    let text, wait = "", go;
    if (a.status === "blocked") {
      text = askedFor(a);
      if (since) wait = `Waiting ${minutes(now - since)}m.`;
      go = "Answer";
    } else if (a.status === "done") {
      text = "Finished.";
      go = "See result";
    } else if (a.status === "working") {
      text = prev ? "Still working." : "Started.";
      go = "Watch";
    } else {
      text = "Stopped.";
      go = "Go to";
    }
    lines.push({ address: a.address, pane: a.pane ?? null, name: agentName(a), mark: markOf(a), status: a.status, text, wait, go, at: since });
  }
  // An agent that was here when the person left, is gone now, and astrolabe-trouble counts as
  // crashed (its pane still there, two looks without it; CAM-2391). A closed pane or an
  // offline machine is not a crash, so it gets no line. `crashed`: shared
  // "astrolabe.trouble".crashed, keyed by pane, each with the agent's address as `terminal`.
  const here = new Set((Array.isArray(agents) ? agents : []).map((a) => a?.address));
  const down = new Set(Object.values(crashed && typeof crashed === "object" ? crashed : {}).map((c) => c?.terminal).filter((t) => typeof t === "string"));
  for (const [address, prev] of Object.entries(was)) {
    if (here.has(address) || !down.has(address) || !prev || prev.status === "done" || prev.status === "idle") continue;
    lines.push({ address, pane: null, name: clean(prev.name, 40) || "agent", mark: prev.mark, status: "gone", text: "Crashed.", wait: "", go: "" });
  }
  const rank = { blocked: 0, gone: 1, done: 2, working: 3 };
  lines.sort((x, y) => (rank[x.status] ?? 4) - (rank[y.status] ?? 4));
  return lines;
}

const RECAP_STATUS = new Set(["blocked", "done", "working", "idle", "gone"]);

// A recap line as drawn: every field cleaned again, since shared state is writable by any mod.
export function recapLine(l) {
  return {
    address: clean(l?.address, 64),
    pane: PANE.test(String(l?.pane ?? "")) ? l.pane : null,
    name: clean(l?.name, 40),
    // The mark: one letter or digit, and a color from the three marks only.
    mark: {
      letter: /^[\p{Lu}\p{N}?]$/u.test(String(l?.mark?.letter ?? "")) ? l.mark.letter : "?",
      color: MARK_COLORS.has(l?.mark?.color) ? l.mark.color : null,
    },
    // The status picks the line's dot (CAM-2797); one of recapLines' own, else none.
    status: RECAP_STATUS.has(l?.status) ? l.status : "",
    text: clean(l?.text, 80),
    wait: clean(l?.wait, 40),
    go: clean(l?.go, 12) || "Go to",
    at: Number.isFinite(l?.at) && l.at > 0 ? l.at : null,
  };
}

// A recap this old is dropped, read or not.
export const RECAP_TTL_MS = 12 * 3600 * 1000;

// "Since you left · 47m" for a stretch away.
export function awayLabel(leftAt, backAt) {
  const span = Number(backAt) - Number(leftAt);
  const m = minutes(Number.isFinite(span) ? Math.max(0, span) : 0);
  return m < 120 ? `Since you left · ${m}m` : `Since you left · ${Math.floor(m / 60)}h ${m % 60}m`;
}

// The same stretch for the tray: "47m", "2h 10m".
export function awaySpan(leftAt, backAt) {
  const m = minutes(Math.max(0, Number(backAt) - Number(leftAt)) || 0);
  return m < 60 ? `${m}m` : `${Math.floor(m / 60)}h ${m % 60}m`;
}

// ── Script detail (Linear CAM-2361) ──────────────────────────────────────────
// The detail draws a staged desk script, its hash and a Skip. It never runs one: forgectl's
// ADR-0016 bars every scripting path to `desk run`, and a mod's exec is one, so Run waits for
// a native control.

export const SCRIPT_LINES = 400;
const SHA = /^[0-9a-f]{64}$/;

// Text as written, with newlines and tabs kept and every other control, format, bidi,
// default-ignorable, variation-selector or filler character drawn as a \u{…} escape
// (backslashes doubled), the set forgectl's termsafe counts as hidden.
const RISKY = /[\\\p{Cc}\p{Cf}\p{Cs}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\p{Variation_Selector}\u2800\u115f\u1160\u3164\uffa0]/gu;
export function visible(text, max = 20000, oneLine = false) {
  const s = String(text ?? "").replace(/\r\n/g, "\n");
  const shown = s.replace(RISKY, (c) => (c === "\\" ? "\\\\" : (c === "\n" || c === "\t") && !oneLine ? c : `\\u{${c.codePointAt(0).toString(16)}}`));
  const chars = Array.from(shown);
  return chars.length > max ? chars.slice(0, max - 1).join("") + "…" : shown;
}

// Why a `forgectl desk` call failed, in words a person can act on. With --json forgectl prints
// {"error","code"} on stderr; an older one, or a crash, prints plain text. Cleaned to one line.
export function forgectlError(r) {
  const raw = String(r?.stderr ?? "");
  let said = null;
  try { said = JSON.parse(raw)?.error; } catch { said = null; }
  return clean(typeof said === "string" ? said : raw, 240);
}

// forgectl 0.72 and older have no `desk status --script`: the call exits 2 on the unknown flag, so
// the detail reads the item again without it and draws all but the script.
export function noScriptFlag(r) {
  return r?.code !== 0 && /unknown flag: --script\b/.test(forgectlError(r));
}

// The detail's failure, as { title, said, desk }: what happened, forgectl's own words, and whether
// opening the desk could help. `r`: exec's result, or null when forgectl did not start or answer.
export function readFailure(r) {
  if (!r) return { title: "forgectl did not answer.", said: "It isn't installed where Astrolabe looks, or it took too long.", desk: false };
  if (r.code === 0) return { title: "Astrolabe could not read forgectl's answer.", said: "The two may be different versions. The desk reads the script itself.", desk: true };
  const said = forgectlError(r);
  if (/\bno item named\b/.test(said)) return { title: "This script is no longer on the desk.", said, desk: true };
  return { title: "forgectl could not read this script.", said: said || `It exited ${Number(r.code)} and said nothing.`, desk: true };
}

// `forgectl desk status NAME --json --script` as the detail draws it, or null when it is not
// one item. `worker`: the attention row's worker, a label only. `partial`: the answer has no
// `script` key at all, as an older forgectl's (noScriptFlag) doesn't.
export function scriptView(detail, worker, name = detail?.item?.name) {
  const item = detail?.item;
  if (!item || typeof item !== "object" || !DESK_NAME.test(String(item.name ?? "")) || item.name !== name) return null;
  const sha = SHA.test(String(item.sha256 ?? "")) ? item.sha256 : null;
  const script = typeof detail.script === "string" ? detail.script.replace(/\r\n/g, "\n") : null;
  const all = script === null ? [] : script.replace(/\n$/, "").split("\n");
  const lines = all.slice(0, SCRIPT_LINES).map((l, i) => ({ n: i + 1, t: visible(l, 400) }));
  const hidden = Number(detail.script_hidden_runes) > 0 || detail.script_utf8 === false;
  const matches = detail.hash_matches === true && sha !== null && detail.script_sha256 === sha;
  const changed = detail.hash_matches === false || (sha !== null && typeof detail.script_sha256 === "string" && detail.script_sha256 !== sha);
  const staged = detail.staged ?? {};
  return {
    name: item.name,
    title: scriptName(item.name),
    state: clean(item.state, 20),
    // forgectl's word for an item in pending/ that can be run or skipped now (desk.StateWaiting).
    pending: item.state === "waiting",
    partial: !Object.hasOwn(detail, "script"),
    who: clean(worker, 60),
    folder: visible(staged.folder, 300, true),
    terminal: PANE.test(String(staged.terminal ?? "")) ? staged.terminal : null,
    note: visible(item.why || item.what || "", 600, true),
    lines,
    more: Math.max(0, all.length - SCRIPT_LINES),
    sha,
    hash: matches ? "matches" : changed ? "changed" : "unknown",
    hidden,
    output: typeof detail.output === "string" ? visible(detail.output, 8000) : null,
  };
}

// Skip, for a waiting item only. The dashboard's u brings it back.
export function skipArgv(view) {
  if (!view?.pending || !DESK_NAME.test(String(view.name ?? ""))) return null;
  return ["desk", "skip", view.name, "--reason", "Skipped from the Asks panel", "--json"];
}

// The agent that staged it, only when it is live and not waiting on a prompt: focus on a
// blocked agent would hand it the person's next Enter.
// Returns { pane, name }: the button is labelled with the agent it focuses, not the stager's
// claim. Check it again at the click; an agent can turn blocked while the detail is open.
export function askTarget(view, list) {
  if (!view?.terminal) return null;
  const a = (Array.isArray(list) ? list : []).find((x) => x?.address === view.terminal);
  if (!a || a.status === "blocked" || !PANE.test(String(a.pane ?? ""))) return null;
  return { pane: a.pane, name: agentName(a) };
}

// A desk item name, or null: the only names the detail reads or skips.
export function deskName(name) {
  return DESK_NAME.test(String(name ?? "")) ? String(name) : null;
}

// Spend while away, from the cost ledger's today total at the leave and at the return: null
// across midnight (the ledger starts over) or with no ledger at the return; no spend at the
// leave counts as 0.
export function awaySpend(atLeave, atReturn, leftAt, backAt) {
  const day = (ms) => { const d = new Date(ms); return `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`; };
  if (!Number.isFinite(leftAt) || !Number.isFinite(backAt) || day(leftAt) !== day(backAt)) return null;
  if (!Number.isFinite(atReturn)) return null;
  const spend = atReturn - (Number.isFinite(atLeave) ? atLeave : 0);
  return spend >= 0 && spend < 1e7 ? spend : null;
}

// A spend from shared state, or null: any mod can write the recap.
export function spendShown(v) {
  return Number.isFinite(v) && v >= 0 && v < 1e7 ? v : null;
}

// ── Answer a question in its row (FORK(ask-answer)) ──────────────────────────
// The row reads the ask with `forgectl desk asks ID --json` and answers through the app's
// askAnswer (src/fork/ask_host.rs), which records the answer as the person's.

const ASK_ID = /^ask-[a-z0-9]{1,28}$/;
// An ask's id, or null: the only ids the row reads or answers.
export function askId(tag) {
  return ASK_ID.test(String(tag ?? "")) ? String(tag) : null;
}

// forgectl's buckets, in the words `desk ui` groups them under.
const BUCKETS = { now: "needed now", soon: "when you have 10 minutes", optional: "optional", coming: "coming up" };

// An asker's link as { label, host, url }, or null: http(s) only, no user part. The host is always
// drawn beside the label (punycode, as URL gives it), since the label is the asker's.
export function askLink(l) {
  let u;
  try { u = new URL(String(l?.url ?? "")); } catch { return null; }
  if ((u.protocol !== "https:" && u.protocol !== "http:") || u.username || u.password || !u.host) return null;
  return { label: clean(l?.label, 60), host: u.host, url: u.href };
}

// Confirmation state for a link clicked inside an asker's Markdown steps: shows the validated
// host (punycode, as URL gives it) before navigation, since link text is the asker's.
export function askLinkConfirm(url) {
  const l = askLink({ url });
  return l ? { host: l.host, url: l.url, prompt: `Open ${l.host}?` } : null;
}

// The asker's steps as Markdown to draw: control, bidi and zero-width characters gone, line breaks
// kept, and no image (a word joiner splits each `![`, as the Doc pane does for an untrusted file).
export function askSteps(text, max = 12000) {
  const s = String(text ?? "").replace(/\r\n/g, "\n").split("\n").map((l) => l.replace(/\t/g, "    ").replace(UNSAFE, " ")).join("\n").trim();
  const chars = Array.from(s);
  return (chars.length > max ? `${chars.slice(0, max).join("")}…` : s).replace(/!(?=\[)/g, "!\u2060");
}

const ALLOW = ["done", "reply", "link", "snooze"];
// `forgectl desk asks ID --json` as the row draws it, or null when it is not that ask.
// → { id, from, at, steps, links, open, state, allow: Set }
export function askView(parsed, id) {
  const a = parsed?.ask;
  if (!a || typeof a !== "object" || a.id !== id || !askId(id)) return null;
  const at = Date.parse(a.at ?? "");
  const state = clean(parsed.state, 20);
  return {
    id,
    from: clean(a.from, 60),
    at: Number.isFinite(at) ? at : null,
    steps: askSteps(a.steps),
    links: (Array.isArray(a.links) ? a.links : []).slice(0, 10).map(askLink).filter(Boolean),
    state,
    open: state === "open" || state === "snoozed",
    allow: new Set((Array.isArray(a.allow) ? a.allow : []).filter((k) => ALLOW.includes(k))),
  };
}

// What Send sends for the text in the box: a bare http(s) address goes as a link where the ask
// takes one, anything else as a reply. Null when there is nothing to send or the ask takes neither.
export function typedAnswer(text, allow) {
  const value = String(text ?? "").trim();
  if (!value) return null;
  if (allow?.has("link") && !/\s/.test(value) && askLink({ url: value })) return { kind: "link", value };
  return allow?.has("reply") ? { kind: "reply", value } : null;
}

// The line over the box, by what the ask takes; null draws no box.
export function answerHint(allow) {
  if (allow?.has("reply")) return allow.has("link") ? "Type your answer or paste a link." : "Type your answer.";
  return allow?.has("link") ? "It wants a link back." : null;
}

// What an answer came to: { ok: true, notified } or { ok: false, why }. `r`: askAnswer's result.
// The answer counts only when forgectl's own record says so.
export function answerResult(r, id) {
  if (r?.code === 0) {
    let parsed = null;
    try { parsed = JSON.parse(r.stdout); } catch { parsed = null; }
    if (parsed?.response?.ask === id) return { ok: true, unheard: Boolean(parsed.notify_error) };
    return { ok: false, why: "forgectl's reply could not be read. Check the desk before you answer again." };
  }
  if (r?.code === 127) return { ok: false, why: "forgectl isn't installed where Astrolabe looks." };
  return { ok: false, why: forgectlError(r) || `forgectl exited ${Number(r?.code)}.` };
}

// How many questions `forgectl desk tidy --json` closed. It exits 1 when it could not read some, so
// the exit code is not the answer; an older forgectl's error is none.
export function tidied(r) {
  try {
    const gone = JSON.parse(String(r?.stdout ?? "")).withdrawn;
    return Array.isArray(gone) ? gone.length : 0;
  } catch {
    return 0;
  }
}

// ── Relay approvals and forms (Linear CAM-2541) ──────────────────────────────
// The relay's waiting approvals and forms, from shared "astrolabe.state" (the background
// needs-you copy reads the relay's state.json on every layout and publishes it there). An
// unseen approval times out as a deny, so every item with an id is listed: none is dropped
// for its kind, its harness or a session the app can't place.
//
// An approval is drawn only as the app's native card, named by its id: the card reads the
// relay's file itself, and only its Review window approves. A question (`asks`: how many it holds)
// has the app's own card too, `questionCard(id)`; any other form opens the relay's page.
//
// → { approvals: [{ id }], forms: [{ id, session, title, asks }], read, unreadable }
//   read: the background copy has read the file at least once (or found none);
//   unreadable: the file is there and won't parse, so nothing here may say "all clear".
const ID_MAX = 256;
const ok = (v) => typeof v === "string" && v.length > 0 && v.length <= ID_MAX;
// A relay session id, as the needs-you copy takes it in astrolabe-needs-you.form:<session>.
const SESSION = /^[A-Za-z0-9_][A-Za-z0-9_-]{0,127}$/;
export function relayAsks(state) {
  const s = state && typeof state === "object" ? state : null;
  const approvals = [];
  const forms = [];
  const seen = new Set();
  for (const i of Array.isArray(s?.needsYou) ? s.needsYou : []) {
    if (!ok(i?.id) || seen.has(`a:${i.id}`)) continue;
    seen.add(`a:${i.id}`);
    approvals.push({ id: i.id });
  }
  for (const f of Array.isArray(s?.forms) ? s.forms : []) {
    if (!ok(f?.id) || seen.has(`f:${f.id}`)) continue;
    seen.add(`f:${f.id}`);
    const asks = f.inputKind === "question" && Array.isArray(f.questions) ? f.questions.length : 0;
    // The row is the question's heading, so a question is whole here; several each stand on the card.
    const title = asks > 1 ? `${asks} questions for you` : clean(asks ? f.questions[0]?.question : f.title, asks ? 2000 : 120);
    forms.push({ id: f.id, session: SESSION.test(String(f.sessionId ?? "")) ? f.sessionId : null, title: title || "Input needed", ...(asks > 0 && { asks }) });
  }
  return { approvals, forms, read: s !== null, unreadable: s?.unreadable === true };
}

// Who asked, and where: { who: "Retry fix · Claude Code", open: { command, args } | null }, from the relay's
// sessions (shared "astrolabe.sessions") and the open panes. A chat already open is shown, not opened twice.
const HARNESSES = { "claude-code": "Claude Code", pi: "Pi", codex: "Codex", acp: "ACP" };
export function askedBy(session, sessions, panes) {
  const s = (Array.isArray(sessions) ? sessions : []).find((x) => session && x?.id === session);
  const who = [clean(s?.topic, 80), HARNESSES[s?.harness]].filter(Boolean).join(" · ") || "An agent";
  const pane = (Array.isArray(panes) ? panes : []).find((p) => session && p?.mod === "astrolabe-session" && p.session === session)?.pane;
  if (pane) return { who, open: { command: "pane.focus", args: { pane } } };
  return { who, open: session ? { command: "tab.new", args: { mod: "astrolabe-session", props: { session } } } : null };
}

// How many relay items the Asks row counts: approvals and forms, and one for a state file
// that won't parse (something may be waiting in it).
export function relayCount(relay) {
  return (relay?.approvals?.length ?? 0) + (relay?.forms?.length ?? 0) + (relay?.unreadable ? 1 : 0);
}

// ── Agents waiting on a prompt (Linear CAM-2797) ─────────────────────────────
// The agents the background needs-you copy counted as waiting (blocked, with no relay approval
// for the same session), from shared "astrolabe.state" `waitingAgents`. Listed from what was
// counted, not from agents() again, so the list and the count are one set. Any mod can write
// shared state: every field is checked and cleaned here.
// → [{ key, kind: "agent", group: "agent", reason, label, title, detail, at, open: { kind: "pane", pane } }]
// A terminal address as agents() gives one ("t1", "vps/t4"), for an agent with no pane.
const ADDRESS = /^[A-Za-z0-9_][A-Za-z0-9_./:-]{0,127}$/;
const REASON_LABELS = { permission: "Permission", question: "Question", auth: "Sign in", error: "Error" };
export function waitingRows(state, spaceList = [], now = Date.now()) {
  const list = Array.isArray(state?.waitingAgents) ? state.waitingAgents : [];
  const names = new Map((Array.isArray(spaceList) ? spaceList : []).filter((s) => typeof s?.id === "string").map((s) => [s.id, clean(s.name, 40)]));
  const rows = [];
  for (const a of list) {
    // Every entry is a row, since every one was counted: one with no usable pane or address
    // still lists, with a verb drawn quiet.
    const o = a && typeof a === "object" ? a : {};
    const pane = PANE.test(String(o.pane ?? "")) ? o.pane : null;
    const address = !pane && ADDRESS.test(String(o.address ?? "")) ? o.address : null;
    const reason = typeof o.reason === "string" && Object.hasOwn(REASON_LABELS, o.reason) ? o.reason : o.reason === "attention" ? "attention" : "";
    const at = Number.isFinite(o.since) && o.since > 0 && o.since <= now ? o.since : null;
    const who = [clean(o.name, 40) || "agent", names.get(o.space) || ""].filter(Boolean).join(" · ");
    const where = [who, at ? ageLabel(now - at) : ""].filter(Boolean).join(" · ");
    const open = pane ? { kind: "pane", pane } : address ? { kind: "pane", terminal: address } : null;
    rows.push({ key: `agent-${rows.length}-${pane ?? address ?? "x"}`, kind: "agent", group: "agent", reason, label: REASON_LABELS[reason] ?? "Question", title: askedFor({ reason, attention: o.attention }), who, detail: where, at, open });
  }
  return rows;
}

// How long an ask has waited, in a row's detail or the heading: "4m", "2h", "3d".
export const ageLabel = (ms) => age(ms) || "just now";

// The one count (CAM-2797): every approval, form, waiting agent, blocking review item and forgectl
// row something is stopped on (`rows`: `arrange`'s blocking ones), plus one for a relay file that won't parse (something may be waiting in it). The
// needs-you copy's pendingCount is the same sum, so every surface shows this number.
export function inboxCount(relay, waiting, rows, reviews = []) {
  return relayCount(relay) + (Array.isArray(waiting) ? waiting.length : 0) + (Array.isArray(rows) ? rows.length : 0) + openReviews(reviews).filter((r) => r.blocking && !r.clearing).length;
}

// The panel heading's words after "Needs you": "1 blocking · 3 for you". `n`: everything listed above the folded line.
export function inboxLine(n, blocking) {
  const b = Math.min(n, Math.max(0, blocking));
  return [b ? `${b} blocking` : "", n - b ? `${n - b} for you` : ""].filter(Boolean).join(" · ") || "nothing waiting";
}

// ── Review items (docs/fork/review-items.md) ─────────────────────────────────
// The items sessions raised in their `review_dir` folders, as the background needs-you copy read
// them (shared "astrolabe.reviews"). Any mod can write shared state: every field is checked and
// cleaned here. The pane answers through reviewAnswer, which checks the folder again itself.
// → [{ key, kind: "review", label, title, detail, at, state, blocking, review: { dir, id, terminal, waiting, kind, file } }]
const REVIEW_KINDS = { plan: "Plan", slate: "Questions", findings: "Findings", risk: "Risk", handoff: "Handoff" };
const REVIEW_STATES = new Set(["open", "answered", "delivered", "superseded", "expired", "orphaned", "stuck"]);
const REVIEW_ID = /^[a-z0-9-]{1,64}$/; // review.rs is_id
// review.rs `absolute`: starts with `/`, no second separator right after it, no `..` split on `/` or `\`.
const absolute = (p) => typeof p === "string" && p.startsWith("/") && !/^\/[\\/]/.test(p) && p.length <= 4096 && !p.split(/[\\/]/).includes("..");
export const REVIEW_ROWS_MAX = 64;
// `sent`: keys this panel answered whose new state the background copy hasn't read yet: they show
// as answered, so a second click can't try again. `clearing`: "undo" while a clear can still be
// taken back, then "writing"; such a row waits on nobody.
export function reviewRows(shared, names = new Map(), now = Date.now(), sent = new Set()) {
  const out = [];
  const seen = new Set();
  for (const r of Array.isArray(shared?.rows) ? shared.rows : []) {
    if (out.length >= REVIEW_ROWS_MAX) break;
    const o = r && typeof r === "object" ? r : {};
    if (!absolute(o.dir) || !REVIEW_ID.test(String(o.id ?? "")) || !Object.hasOwn(REVIEW_KINDS, o.kind) || !REVIEW_STATES.has(o.state)) continue;
    // An id has no "@", so the first one ends it: no two folders and ids give one key.
    const key = `review:${o.id}@${o.dir}`;
    if (seen.has(key)) continue;
    seen.add(key);
    const terminal = ADDRESS.test(String(o.terminal ?? "")) ? o.terminal : null;
    const at = Number.isFinite(o.raisedMs) && o.raisedMs > 0 && o.raisedMs <= now ? o.raisedMs : null;
    const blocking = o.urgency === "blocking";
    const state = o.state === "open" && sent.has(key) ? "answered" : o.state;
    const who = (terminal && clean(names.get(terminal), 40)) || "a session";
    const why = REVIEW_WHY[state] ?? "";
    const clearing = o.clearing === "undo" || o.clearing === "writing" ? o.clearing : null;
    const detail = [who, why || (blocking && state === "open" && !clearing ? "the session waits for this" : ""), at ? ageLabel(now - at) : ""].filter(Boolean).join(" · ");
    out.push({
      key, kind: "review", label: REVIEW_KINDS[o.kind],
      title: clean(o.title, 120) || o.id, who, detail, at, state, blocking: blocking && state === "open",
      clearing,
      review: { dir: o.dir, id: o.id, terminal, waiting: o.waiting === true, kind: o.kind, file: absolute(o.file) ? o.file : null },
    });
  }
  return out;
}
// What a row that changed says, after who raised it.
const REVIEW_WHY = {
  answered: "sent · the session gets it on its next turn",
  delivered: "the session has it",
  superseded: "it changed after it was raised · an old answer won't count",
  expired: "the session stopped waiting",
  orphaned: "the session ended before you answered",
  stuck: "its answer file isn't this item's · ask the session to raise it again",
};
// The ones waiting on the person, and the ones that changed since (listed below them).
export const openReviews = (rows) => (Array.isArray(rows) ? rows : []).filter((r) => r?.state === "open");
export const changedReviews = (rows) => (Array.isArray(rows) ? rows : []).filter((r) => r?.state && r.state !== "open");

// A review row's chip (changed rows only): what happened, in a word.
export const REVIEW_CHIPS = { answered: "Sent", delivered: "Sent", superseded: "Changed", expired: "Expired", orphaned: "Ended", stuck: "Ask again" };

// A review row's verb, by kind: the outcome the click leads to.
const REVIEW_VERBS = { plan: "Review plan", slate: "Review", findings: "Review", risk: "Review", handoff: "Resume" };
export const reviewVerb = (r) => REVIEW_VERBS[r?.review?.kind] ?? "Review";
// Approve on the card is a fast path (docs/fork/review-items.md `choice`).
// Only a plan: a risk call is a yes or no on something hard to undo, so it is read first.
export const canApprove = (r) => r?.state === "open" && r.review?.kind === "plan";
// Clear writes closed.json: the session sees the person dismissed it. Not on a row already answered,
// nor a stuck one (an answer file is already there, so the app can't write one).
export const canClear = (r) => Boolean(r?.state) && !["answered", "delivered", "stuck"].includes(r.state);
