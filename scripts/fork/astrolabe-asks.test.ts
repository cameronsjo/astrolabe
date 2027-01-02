// FORK(astrolabe-asks): the Asks panel (Linear CAM-2359): forgectl's rows as panel rows,
// the filter chips and their counts, the source notes, the away recap, the panel's
// copies and where it opens; and the relay's approvals and forms, which moved here from the
// sidebar's Needs you block (Linear CAM-2541).
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import * as R from "../../defaults/mods/astrolabe-asks/rows.js";
import * as RV from "../../defaults/mods/astrolabe-needs-you/reviews.js";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const here = (p: string) => new URL(`../../defaults/${p}`, import.meta.url);

// A mod's main.js with its imports dropped, so its pure functions load without the app.
async function load(name: string, names: string[], env: Record<string, unknown> = {}) {
  const source = inlineTokens(await readFile(here(`mods/${name}/main.js`), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "");
  return new Function("View", "div", ...Object.keys(env), `${source}; return { ${names.join(", ")} };`)(class {}, () => ({}), ...Object.values(env));
}

const key = (n: number) => n.toString(16).padStart(16, "0");
const pr = (n: number, extra = {}) => ({ key: key(n), kind: "pr", tag: `cameronsjo/herdr-app#${n}`, n, text: "clean", at: "2026-12-06T10:00:00Z", cost: 3, ...extra });
const desk = (n: number, extra = {}) => ({ key: key(1000 + n), kind: "desk", tag: `${String(n).padStart(2, "0")}-rotate-token.sh`, text: "Rotate the token", hash: "9f3ca41e0000", at: "2026-12-06T09:12:00Z", cost: 2, ...extra });
const answer = (rows: unknown[], sources = { desk: "ok", asks: "ok", herdr: "ok", core: "absent", sweep: "ok" }) => JSON.stringify({ rows, skipped: 0, sources });

test("astrolabe-asks: a ready PR opens its pull request, built only from a well-formed tag", () => {
  const a = R.toAsk(pr(212, { worker: "auth-fix" }));
  // The repository is always named: a sweep entry is a claim any session can write.
  expect(a).toMatchObject({ group: "pr", label: "Pull request", title: "#212 review is clean", detail: "cameronsjo/herdr-app · from auth-fix", open: { kind: "pr", url: "https://github.com/cameronsjo/herdr-app/pull/212", repo: "cameronsjo/herdr-app", n: 212 } });
  expect(R.toAsk(pr(208))?.detail).toBe("cameronsjo/herdr-app");
  for (const tag of ["cameronsjo/herdr-app#0", "cameronsjo/../x#1", "cameronsjo/..#1", "a b/c#1", "cameronsjo/herdr-app#1/../../x", "-x/y#1", "https://evil/x#1", "x/y#1?a=b", "x/y#12345678901"]) {
    expect(R.toAsk(pr(1, { tag }))).toBeNull();
  }
  expect(R.prTarget("o/r.js#7")?.url).toBe("https://github.com/o/r.js/pull/7");
});

test("astrolabe-asks: a staged script names its file, who staged it, and opens as a script", () => {
  const a = R.toAsk(desk(17, { worker: "docs-pass" }));
  expect(a).toMatchObject({ group: "script", label: "Script", title: "rotate-token.sh", detail: "from docs-pass · runs in the desk", open: { kind: "script", name: "17-rotate-token.sh" } });
  // No worker: the note says what it does.
  expect(R.toAsk(desk(3))?.detail).toBe("Rotate the token · runs in the desk");
  // A name that is not a desk item name gives no row.
  expect(R.toAsk(desk(1, { tag: "../../etc/passwd" }))).toBeNull();
  expect(R.toAsk(desk(1, { tag: "17-a b.sh" }))).toBeNull();
});

test("astrolabe-asks: a blocked worker stays on its agent's row, and a desk ask is answered in its row", () => {
  expect(R.toAsk({ key: key(5), kind: "worker", tag: "prompt", text: "blocked", at: "2026-12-06T09:00:00Z" })).toBeNull();
  // An ask never moves focus, even if a pane is named: its text is the asker's.
  const ask = R.toAsk({ key: key(6), kind: "ask", tag: "ask-1a2b3c4d", text: "Approve the deploy key", bucket: "now", pane: "p3", at: "2026-12-06T09:00:00Z" });
  expect(ask).toMatchObject({ group: "other", label: "Question", title: "Approve the deploy key", detail: "needed now", open: { kind: "ask", id: "ask-1a2b3c4d" } });
  expect(R.rowVerb(ask)).toBe("Answer");
  // A tag that isn't an ask id never reaches forgectl: the row opens the desk's own screen.
  for (const tag of [undefined, "", "--dir", "ask-1A", "ask-1 2", "ask-../x"]) {
    const row = R.toAsk({ key: key(6), kind: "ask", tag, text: "Approve", bucket: "constructor" });
    expect(row).toMatchObject({ detail: "constructor · answer in the desk", open: { kind: "desk", asks: true } });
    expect(R.rowVerb(row)).toBe("Answer");
  }
  // Retired drain rows, unknown kinds and bad keys give no row.
  expect(R.toAsk({ key: key(8), kind: "drain", tag: "slots-hold", text: "worker launches are held" })).toBeNull();
  expect(R.toAsk({ key: key(9), kind: "factory" })).toBeNull();
  expect(R.toAsk({ ...pr(1), key: "not-a-key" })).toBeNull();
});

test("astrolabe-asks: forgectl's answer parses to rows, one per key, and anything else is no answer", () => {
  const parsed = R.parseAttention(answer([pr(212), pr(212), desk(17), { junk: true }]));
  // Shared state keeps forgectl's own rows; every reader derives panel rows from them.
  expect(parsed?.raw.length).toBe(3);
  expect(R.asksFrom(parsed!.raw).map((r) => r.label)).toEqual(["Pull request", "Script"]);
  // A forged panel row in shared state is not a forgectl row: no link comes out of it.
  expect(R.asksFrom([{ key: key(1), kind: "pr", tag: "x", open: { kind: "url", url: "https://evil.example" } }])).toEqual([]);
  expect(R.asksFrom(undefined)).toEqual([]);
  expect(parsed?.sources).toMatchObject({ desk: "ok", sweep: "ok" });
  expect(R.parseAttention("not json")).toBeNull();
  expect(R.parseAttention(JSON.stringify({ rows: "x" }))).toBeNull();
  expect(R.parseAttention("")).toBeNull();
});

test("astrolabe-asks: every row has a verb that names what it does, and the desk opens on this computer", () => {
  const rows = R.asksFrom(R.parseAttention(answer([pr(1), pr(2), desk(3), desk(4), desk(5), { key: key(6), kind: "ask", text: "x" }]))!.raw);
  // Buttons name the outcome, never a bare "Open" (CAM-2797), and every row has one.
  expect(R.rowVerb({ open: { kind: "script" } })).toBe("Read and run");
  expect(R.rowVerb({ open: { kind: "pr" } })).toBe("Review diff");
  expect(R.rowVerb({ open: { kind: "pane" } })).toBe("Answer");
  expect(R.rowVerb({ open: { kind: "pane" }, reason: "permission" })).toBe("Review");
  expect(R.rowVerb({ open: { kind: "pane" }, reason: "auth" })).toBe("Sign in");
  for (const r of rows) expect(r.open).not.toBeNull();
  // The desk tab is a fixed argv, with nothing from an item in it.
  expect(R.DESK_TAB).toEqual({ name: "Desk", argv: ["forgectl", "desk"] });
  // Answer opens `desk ui`: the plain dashboard lists scripts only, so a question isn't there.
  expect(R.deskTab([{ id: "l", machine: null }], R.ASKS_TAB)).toEqual({ name: "Desk asks", argv: ["forgectl", "desk", "ui"], space: "l" });
  // The desk tab opens on this computer: the active space if local, else the first local one.
  expect(R.deskTab([{ id: "r", machine: "box", active: true }, { id: "l", machine: null }])).toEqual({ name: "Desk", argv: ["forgectl", "desk"], space: "l" });
  expect(R.deskTab([{ id: "l1", machine: null }, { id: "l2", machine: null, active: true }])?.space).toBe("l2");
  expect(R.deskTab([{ id: "r", machine: "box", active: true }])).toBeNull();
  expect(R.deskTab(null)).toBeNull();
});

test("astrolabe-asks: what is blocking comes first, and what can wait folds into one line that counts nowhere", () => {
  const now = Date.parse("2026-12-22T12:00:00Z");
  const ago = (days: number) => new Date(now - days * 24 * 3600000).toISOString();
  const ask = (n: number, bucket: string, days: number) => ({ key: key(n), kind: "ask", tag: `ask-0000000${n}`, text: `q${n}`, bucket, at: ago(days) });
  const raw = [
    pr(1, { at: ago(1) }), desk(2, { at: ago(3) }), ask(3, "soon", 2), ask(4, "optional", 1), ask(5, "coming", 1),
    ask(6, "now", 23), ask(7, "soon", 15), desk(8, { at: ago(20) }),
  ];
  const { blocking, yours, later } = R.arrange(R.asksFrom(raw), now);
  const keys = (rows: any[]) => rows.map((r) => r.key);
  // Needed now never folds, however old. Each part is oldest first.
  expect(keys(blocking)).toEqual([key(6)]);
  expect(keys(yours)).toEqual([key(1002), key(3), key(1)]);
  expect(keys(later)).toEqual([key(1008), key(7), key(4), key(5)]);
  expect(later[1].detail).toBe("when you have 10 minutes · 15d");
  // Counted: only what something is stopped on.
  expect(R.countRows(raw, now)).toBe(1);
  expect(R.listedRows(raw, now)).toBe(1 + yours.length);
  expect(R.laterLine(later)).toBe("2 optional, 2 over 2 weeks old");
  expect(R.laterLine(later.slice(0, 1))).toBe("1 over 2 weeks old");
  // Two weeks to the minute still counts; a row with no time never folds for its age.
  expect(R.arrange(R.asksFrom([ask(1, "soon", 14)]), now).yours.length).toBe(1);
  expect(R.arrange(R.asksFrom([{ ...ask(1, "soon", 1), at: "" }]), now).yours.length).toBe(1);
  expect([R.restLine(0), R.restLine(10)]).toEqual(["", "10 can wait"]);
  // A PR row's time is the last sweep, so an old sweep never folds the PRs it found.
  expect(R.arrange(R.asksFrom([pr(1, { at: ago(15) })]), now)).toMatchObject({ yours: [{ kind: "pr" }], later: [] });
  expect(R.arrange(undefined, now)).toEqual({ blocking: [], yours: [], later: [] });
  expect(R.inboxLine(4, 1)).toBe("1 blocking · 3 for you");
  expect(R.inboxLine(2, 2)).toBe("2 blocking");
  expect(R.inboxLine(3, 0)).toBe("3 for you");
  expect(R.inboxLine(0, 0)).toBe("nothing waiting");
});

test("astrolabe-asks: a source that is down gets one quiet note; the others still list", () => {
  const notes = R.sourceNotes({ desk: "error", asks: "ok", sweep: "ok", sweepGeneratedAt: "" }, null);
  expect(notes).toContain("Scripts are not listed: the desk could not be read.");
  expect(notes.some((n) => n.startsWith("PRs"))).toBe(false);
  // forgectl itself missing: one note for its rows.
  expect(R.sourceNotes(null, "it exited 1")[0]).toBe("forgectl could not be read (it exited 1); any rows shown are from its last answer.");
  // Everything read: no notes. The Factory has no source yet (CAM-2364) and the panel stays quiet about it.
  expect(R.sourceNotes({ desk: "ok", asks: "ok", sweep: "ok", sweepGeneratedAt: "" }, null)).toEqual([]);
  const now = Date.parse("2026-12-07T12:00:00Z");
  expect(R.sourceNotes({ desk: "ok", asks: "remote", sweep: "ok", sweepGeneratedAt: "2026-12-06T00:00:00Z" }, null, now)).toEqual([
    "Desk asks live on another machine and are not listed here.",
    "PRs are from a sweep 1d ago.",
  ]);
});

test("astrolabe-asks: only a full read may say all clear", () => {
  const ok = { desk: "ok", asks: "ok", sweep: "ok", sweepGeneratedAt: "" };
  expect(R.complete({ raw: [], sources: ok, failure: null })).toBe(true);
  expect(R.complete({ raw: [], sources: null, failure: "it exited 1" })).toBe(false);
  expect(R.complete({ raw: [], sources: { ...ok, desk: "error" }, failure: null })).toBe(false);
  expect(R.complete({ raw: [], sources: { ...ok, sweep: "malformed" }, failure: null })).toBe(false);
  expect(R.complete({ raw: [], sources: { ...ok, asks: "unavailable" }, failure: null })).toBe(false);
  // Nothing there yet (no sweep run) is a full read of nothing.
  expect(R.complete({ raw: [], sources: { ...ok, sweep: "absent" }, failure: null })).toBe(true);
  expect(R.complete(undefined)).toBe(false);
  // An older forgectl that omits its sources, or a status word this code doesn't know, is not a full read.
  expect(R.complete(R.parseAttention('{"rows":[]}') && { ...R.parseAttention('{"rows":[]}')!, failure: null })).toBe(false);
  expect(R.complete({ raw: [], sources: { ...ok, desk: "busy" }, failure: null })).toBe(false);
  // Asks on another machine: the rest was read, and the panel names what it can't list.
  expect(R.complete({ raw: [], sources: { ...ok, asks: "remote" }, failure: null })).toBe(true);
});

test("astrolabe-asks: text from forgectl is one clean line", () => {
  expect(R.clean("a‮bc​\nd\te")).toBe("a bc d e");
  expect(R.clean("x".repeat(300)).length).toBe(200);
  expect(R.clean(null)).toBe("");
  for (const c of ["\u061c", "\u00ad", "\u034f", "\u3164", "\ufff9", "\u{e0041}", "\u2066"]) expect(R.clean(`a${c}b`)).toBe("a b");
  // Cut by character, never inside a surrogate pair.
  expect(R.clean("\u{1f600}".repeat(5), 3)).toBe("\u{1f600}\u{1f600}…");
});

test("astrolabe-asks: Since you left lists each agent that changed, blocked first, and none that didn't", () => {
  const ag = (address: string, status: string, seq: number, extra = {}) => ({ address, pane: `p-${address}`, status, seq, since: null, tab_name: address, ...extra });
  const before = R.snapshot([ag("t1", "working", 1), ag("t2", "working", 2), ag("t3", "working", 3)]);
  const now = Date.parse("2026-12-07T12:00:00Z");
  const lines = R.recapLines(before, [ag("t1", "done", 4), ag("t2", "working", 2), ag("t3", "blocked", 5, { since: now - 31 * 60000, pane_name: "auth-fix" }), ag("t4", "working", 1)], now);
  expect(lines.map((l) => [l.name, l.text, l.wait, l.go])).toEqual([
    ["auth-fix", "Asked for you.", "Waiting 31m.", "Answer"],
    ["t1", "Finished.", "", "See result"],
    ["t4", "Started.", "", "Watch"],
  ]);
  expect(R.recapLines(before, [ag("t1", "working", 1), ag("t2", "working", 2), ag("t3", "working", 3)], now)).toEqual([]);
  // An agent gone since the leave that astrolabe-trouble counts as crashed: a line, no link.
  const crashed = { "p-t2": { pane: "p-t2", terminal: "t2" } };
  const gone = R.recapLines(before, [ag("t1", "working", 1), ag("t3", "blocked", 5)], now, crashed);
  expect(gone.map((l) => [l.name, l.status, l.text, l.pane])).toEqual([["t3", "blocked", "Asked for you.", "p-t3"], ["t2", "gone", "Crashed.", null]]);
  // Gone but not crashed (a closed pane, an offline machine): no line.
  expect(R.recapLines(before, [ag("t1", "working", 1), ag("t3", "working", 3)], now)).toEqual([]);
  expect(R.recapLines(before, [ag("t1", "working", 1), ag("t3", "working", 3)], now, { x: "junk" })).toEqual([]);
  // Spend while away: same day only; nothing at the leave counts as 0; shared values bounded.
  const noon = new Date(2026, 11, 7, 12).getTime();
  expect(R.awaySpend(2, 5.5, noon, noon + 3600000)).toBe(3.5);
  expect(R.awaySpend(null, 4, noon, noon + 3600000)).toBe(4);
  expect(R.awaySpend(20, 3, noon, noon + 13 * 3600000)).toBeNull();
  expect(R.awaySpend(2, null, noon, noon + 60000)).toBeNull();
  expect([R.spendShown(-5), R.spendShown(1e300), R.spendShown("3"), R.spendShown(2.5)]).toEqual([null, null, null, 2.5]);
  // One that had finished before the person left is not news.
  expect(R.recapLines(R.snapshot([ag("t9", "done", 1)]), [], now)).toEqual([]);
  expect(R.awayLabel(0, 47 * 60000)).toBe("Since you left · 47m");
  expect(R.awayLabel(0, 150 * 60000)).toBe("Since you left · 2h 30m");
  expect(R.awayLabel("x", undefined)).toBe("Since you left · 1m");
  expect(R.clean("a\ud800b")).toBe("a b");
  expect(R.AWAY_MS).toBe(15 * 60000);
  // A recap line from shared state is cleaned again and its pane checked.
  expect(R.recapLine({ address: "t1", pane: "bad pane", name: "a\u202eb", text: "x", go: "" })).toEqual({ address: "t1", pane: null, name: "a b", mark: { letter: "?", color: null }, status: "", at: null, text: "x", wait: "", go: "Go to" });
  // What a blocked agent asked for, from its reason, and its harness mark.
  expect(R.askedFor({ reason: "permission" })).toBe("Asked to run a command.");
  expect(R.askedFor({ reason: "question" })).toBe("Asked you a question.");
  expect(R.askedFor({ reason: "attention", attention: "Pick a branch\u202e" })).toBe("Pick a branch.");
  expect(R.askedFor({ reason: null })).toBe("Asked for you.");
  expect(R.markOf({ program: { key: "claude", name: "Claude Code" } })).toEqual({ letter: "C", color: "ansi13" });
  expect(R.markOf({ app: "codex" })).toEqual({ letter: "X", color: "ansi6" });
  expect(R.markOf({ program: { name: "aider" } })).toEqual({ letter: "A", color: null });
  // A mark from shared state: one letter, a known color, or the neutral mark.
  expect(R.recapLine({ address: "t1", mark: { letter: "<b>", color: "red" } }).mark).toEqual({ letter: "?", color: null });
  expect(R.recapLine({ address: "t1", mark: { letter: "X", color: "ansi6" } }).mark).toEqual({ letter: "X", color: "ansi6" });
});

test("astrolabe-asks: its copies, its commands, and where the tray and the script detail open", async () => {
  const { copyRole, commandAction, panelSpot, traySpot, panelOpen } = await load("astrolabe-asks", ["copyRole", "commandAction", "panelSpot", "traySpot", "panelOpen"]);
  expect(copyRole({ background: true })).toBe("background");
  expect(copyRole({ overlay: "o3" })).toBe("panel");
  expect(copyRole({ overlay: "o4", part: "script", name: "17-a.sh" })).toBe("script");
  expect(copyRole({ part: "row" })).toBe("row");
  expect(copyRole({ part: "home" })).toBe("home");
  // An overlay is never Home, whatever part it names.
  expect(copyRole({ overlay: "o5", part: "home" })).toBe("panel");
  expect(commandAction("open")).toBe("open");
  expect(commandAction("refresh:x")).toBe("refresh");
  // show opens and never closes (the oldest-ask jump); it has no palette entry.
  expect(commandAction("show")).toBe("show");
  expect(commandAction("parked")).toBe("parked");
  expect(commandAction("run")).toBeNull();
  const tree = (side: object) => ({ id: "root", children: [{ id: "sidebar", ...side }] });
  expect(panelSpot(tree({ size: { px: 268 } }))).toEqual({ x: 276, y: 54 });
  expect(panelSpot(tree({ size: { px: 268 }, hidden: true }))).toEqual({ x: 8, y: 54 });
  expect(panelSpot(tree({ size: { px: 76 } }), 2)).toEqual({ x: 168, y: 108 });
  // Below the offline banner while it shows.
  const banner = (hidden: boolean) => ({ id: "root", children: [{ id: "sidebar", size: { px: 268 } }, { id: "work", children: [{ id: "trouble-banner", size: { px: 52 }, hidden }] }] });
  expect(panelSpot(banner(false))).toEqual({ x: 276, y: 106 });
  expect(panelSpot(banner(true))).toEqual({ x: 276, y: 54 });
  const huge = { id: "root", children: [{ id: "sidebar", size: { px: -40 } }, { id: "trouble-banner", size: { px: 99999 } }] };
  expect(panelSpot(huge)).toEqual({ x: 8, y: 254 });
  // The tray: right of the sidebar, asked for below the window, which the app moves up to fit.
  expect(traySpot(tree({ size: { px: 268 } }))).toEqual({ x: 276, y: 100000 });
  expect(panelOpen({ id: "o3" })).toBe("o3");
  expect(panelOpen({ closedAt: 5 })).toBeNull();
  expect(panelOpen(null)).toBeNull();
  const manifest = JSON.parse(await readFile(here("mods/astrolabe-asks/mod.json"), "utf8"));
  expect(manifest.commands.map((c: any) => c.command)).toEqual(["astrolabe-asks.show", "astrolabe-asks.parked", "astrolabe-asks.refresh"]);
});

test("astrolabe-asks: the Asks row sits under the sidebar lists, above the foot, and runs in the background", async () => {
  const doc = JSON.parse(await readFile(here("layouts/astrolabe.json"), "utf8"));
  const side = doc.children.find((c: any) => c.id === "sidebar");
  expect(side.children.map((c: any) => c.id)).toEqual(["sidebar-top", "sidebar-lists", "asks", "sidebar-footer"]);
  const row = side.children.find((c: any) => c.id === "asks");
  expect(row).toMatchObject({ type: "block", size: { px: 38 }, content: { mod: "astrolabe-asks", props: { part: "row" } } });
  const rust = await readFile(new URL("../../src/window/fork_mods.rs", import.meta.url), "utf8");
  expect(rust).toMatch(/BACKGROUND: &\[&str\] = &\[[^\]]*"astrolabe-asks"/);
});

// An unanswered relay approval times out as a no, so none may go unseen (CAM-2541).
test("astrolabe-asks: every relay approval and form with an id is listed, whatever its kind or session", () => {
  const state = {
    needsYou: [
      { id: "apr_1", kind: "tool", sessionId: "ses_1", sessionAttributed: true, title: "Bash" },
      { id: "apr_2", kind: "egress", sessionId: "unattributed", sessionAttributed: false, title: "x.example" },
      { id: "apr_3", kind: "something_new" },
      { id: "apr_1", kind: "tool", title: "a duplicate" },
      { title: "no id" }, null, { id: "" }, { id: 7 },
    ],
    forms: [
      { id: "frm_1", sessionId: "ses_2", title: "Confirm\u202e deploy" },
      { id: "frm_2", sessionId: "ses 3", title: "" },
      { id: "frm_3", sessionId: "-h", title: "x" },
    ],
  };
  const r = R.relayAsks(state);
  expect(r.approvals).toEqual([{ id: "apr_1" }, { id: "apr_2" }, { id: "apr_3" }]);
  // A form's title is one clean line; a session id that isn't one opens nothing.
  expect(r.forms).toEqual([{ id: "frm_1", session: "ses_2", title: "Confirm deploy" }, { id: "frm_2", session: null, title: "Input needed" }, { id: "frm_3", session: null, title: "x" }]);
  expect(r).toMatchObject({ read: true, unreadable: false });
  expect(R.relayCount(r)).toBe(6);
  // Nothing published yet: nothing to list, and not read.
  expect(R.relayAsks(undefined)).toEqual({ approvals: [], forms: [], read: false, unreadable: false });
  // A file that won't parse counts as one waiting.
  const bad = R.relayAsks({ needsYou: [], forms: [], unreadable: true });
  expect(R.relayCount(bad)).toBe(1);
});

test("astrolabe-asks: an approval is drawn only as the native card, named by id, and the panel names no approval API", async () => {
  const src = await readFile(here("mods/astrolabe-asks/main.js"), "utf8");
  const rows = await readFile(here("mods/astrolabe-asks/rows.js"), "utf8");
  expect(src).toContain("approvalCard(a.id)");
  expect(src.match(/approvalCard\(/g)?.length).toBe(1);
  const tray = await readFile(here("mods/astrolabe-asks/tray.js"), "utf8");
  for (const f of ["homeview.js", "homelook.js", "home.js"]) expect(await readFile(here(`mods/astrolabe-asks/${f}`), "utf8"), f).not.toMatch(/approvalCard|herdr-native|askAnswer|reviewAnswer|(?<!\.)\bexec\(|\bhc\(/);
  expect(tray).not.toMatch(/approvalCard|herdr-native|askAnswer|reviewAnswer|\bexec\(|\bhc\(/);
  // Each one is drawn whole, before any row, whatever is open.
  expect(tray).toContain("for (const a of relay.approvals) add(this.onHome ? div().flex_none().pb(4).child(this.view.approval(a)) : this.view.approval(a));");
  expect(tray.indexOf("for (const a of relay.approvals)")).toBeLessThan(tray.indexOf("groups.hot.forEach(addItem)"));
  // No key ends, answers or approves: they move, open a row, bring one back or close.
  const keys = tray.slice(tray.indexOf("  key(e, cx) {"), tray.indexOf("  section(t, id"));
  expect(keys).not.toMatch(/run\(|\.end\(|\.answer|sendTyped|approve/i);
  // The menu neither: Return's item goes somewhere, and what ends or clears has no key.
  expect(tray).not.toMatch(/(?:first|copy|entry|goes)\([^\n]*(?:approveAct|answerReview|sendTyped)/);
  expect(tray.match(/\bfirst\([^\n]*(?:\.end\(|dismiss|\.clear|forget)/)?.[0].replace(/, (?:copy|LINE).*$/, "") ?? "").not.toMatch(/end\(|dismiss|clear|forget/);
  for (const word of ["astrolabeResolve", "option_label", "astrolabe-ctl", "operator.sock", "\"deny\""]) {
    expect(`${word}: ${src.includes(word) || rows.includes(word)}`).toBe(`${word}: false`);
  }
  // FORK(review-items): "approve" appears once, as a review item's answer, written by reviewAnswer
  // into the session's own folder (docs/fork/review-items.md). Never a relay approval.
  expect(rows.includes("\"approve\"")).toBe(false);
  expect(src.match(/"approve"/g)?.length).toBe(1);
  expect(src).toContain('this.answerReview(r, { choice: "approve" }, cx)');
  // A form's Open is the needs-you copy's command, which checks the session against its own read.
  expect(src).toContain("run(`astrolabe-needs-you.form:${f.session}`)");
});

test("astrolabe-asks: the astrolabe layout has no Needs you block; the needs-you copy still runs on every layout", async () => {
  const doc = JSON.parse(await readFile(here("layouts/astrolabe.json"), "utf8"));
  const mods: string[] = [];
  const walk = (n: any) => { if (n?.content?.mod) mods.push(n.content.mod); for (const c of n?.children ?? []) walk(c); };
  walk(doc);
  expect(mods).not.toContain("astrolabe-needs-you");
  expect(mods).toContain("astrolabe-asks");
  // The background copy badges the Dock and publishes "astrolabe.state", which the Asks row reads.
  const rust = await readFile(new URL("../../src/window/fork_mods.rs", import.meta.url), "utf8");
  expect(rust).toMatch(/BACKGROUND: &\[&str\] = &\[[^\]]*"astrolabe-needs-you"/);
  // The main layout's Needs you panel (an agents copy) is left alone.
  const main = JSON.parse(await readFile(here("layouts/main.json"), "utf8"));
  const find = (node: any, id: string): any => node?.id === id ? node : (node?.children ?? []).map((c: any) => find(c, id)).find(Boolean) ?? null;
  expect(find(main, "needs-you")?.content?.mod).toBe("agents");
});

// Script detail (Linear CAM-2361).
const sha = "a".repeat(64);
const detail = (extra: Record<string, unknown> = {}, item: Record<string, unknown> = {}) => ({
  item: { name: "17-rotate-token.sh", state: "waiting", sha256: sha, what: "Rotate", why: "The token expires today", ...item },
  staged: { folder: "/Users/c/src/relay", terminal: "t7", pane: "p3" },
  hash_matches: true, script_sha256: sha, script_utf8: true, script_hidden_runes: 0,
  script: "#!/bin/sh\nset -e\nrotate\n", output: null, ...extra,
});

test("astrolabe-asks: the script detail draws the script, the note and the hash as forgectl read them", () => {
  const v = R.scriptView(detail(), "docs-pass")!;
  expect(v).toMatchObject({ name: "17-rotate-token.sh", title: "rotate-token.sh", pending: true, who: "docs-pass", folder: "/Users/c/src/relay", note: "The token expires today", sha, hash: "matches", hidden: false, more: 0 });
  expect(v.lines).toEqual([{ n: 1, t: "#!/bin/sh" }, { n: 2, t: "set -e" }, { n: 3, t: "rotate" }]);
  // Changed bytes, a hash the read didn't check, hidden characters, a long script.
  expect(R.scriptView(detail({ hash_matches: false }), "")!.hash).toBe("changed");
  expect(R.scriptView(detail({ script_sha256: "b".repeat(64) }), "")!.hash).toBe("changed");
  expect(R.scriptView(detail({ hash_matches: null, script_sha256: null }), "")!.hash).toBe("unknown");
  expect(R.scriptView(detail({ script_hidden_runes: 2 }), "")!.hidden).toBe(true);
  expect(R.scriptView(detail({ script_utf8: false }), "")!.hidden).toBe(true);
  const long = R.scriptView(detail({ script: Array.from({ length: 405 }, (_, i) => `echo ${i}`).join("\n") }), "")!;
  expect([long.lines.length, long.more]).toEqual([400, 5]);
  // Not one desk item: nothing to draw.
  expect(R.scriptView({ item: { name: "../x" } }, "")).toBeNull();
  expect(R.scriptView(null, "")).toBeNull();
  expect(R.scriptView(detail({}, { sha256: "nope" }), "")!.sha).toBeNull();
  // The read must be for the item asked about.
  expect(R.scriptView(detail(), "", "18-other.sh")).toBeNull();
  // The note and folder are one line, so they can't draw a second, fake line.
  expect(R.scriptView(detail({}, { why: "ok\nHash matches" }), "")!.note).toBe("ok\\u{a}Hash matches");
  expect(R.deskName("17-a.sh")).toBe("17-a.sh");
  expect(R.deskName("--help")).toBeNull();
});

// What forgectl really prints (tests/fixtures/forgectl-desk/README.md), not what a test imagines.
const deskFile = async (name: string) => await readFile(new URL(`../../tests/fixtures/forgectl-desk/${name}`, import.meta.url), "utf8");

test("astrolabe-asks: a real forgectl answer is a waiting script that can be skipped", async () => {
  const v = R.scriptView(JSON.parse(await deskFile("status-script.json")), "", "01-s")!;
  expect(v).toMatchObject({ state: "waiting", pending: true, partial: false, hash: "matches", note: "demo" });
  expect(v.lines.at(-1)).toEqual({ n: 4, t: "echo hello" });
  expect(R.skipArgv(v)?.slice(0, 3)).toEqual(["desk", "skip", "01-s"]);
});

test("astrolabe-asks: partial status payload without script key still draws the item metadata", async () => {
  const v = R.scriptView(JSON.parse(await deskFile("status-0.72.0.json")), "", "01-s")!;
  expect(v).toMatchObject({ pending: true, partial: true, lines: [], hash: "unknown", output: null });
  expect(v.sha).toMatch(/^[0-9a-f]{64}$/);
  expect(R.skipArgv(v)).not.toBeNull();
});

test("astrolabe-asks: a failed read says what happened in forgectl's own words, never a bare exit code", async () => {
  const gone = R.readFailure({ code: 1, stdout: "", stderr: await deskFile("no-such-item.stderr") });
  expect(gone).toMatchObject({ title: "This script is no longer on the desk.", desk: true });
  expect(gone.said).toContain("no item named 77-nope");
  expect(R.readFailure({ code: 1, stdout: "", stderr: "panic: boom\n\tat x\u202e" })).toEqual({ title: "forgectl could not read this script.", said: "panic: boom at x", desk: true });
  expect(R.readFailure({ code: 3, stdout: "", stderr: "" }).said).toBe("It exited 3 and said nothing.");
  expect(R.readFailure({ code: 0, stdout: "nope", stderr: "" }).desk).toBe(true);
  // forgectl never started: the desk is the same program, so opening it is not offered.
  expect(R.readFailure(null).desk).toBe(false);
});

test("astrolabe-asks: script text shows every hidden character as an escape and keeps its lines", () => {
  expect(R.visible("a\u202eb\u200bc")).toBe("a\\u{202e}b\\u{200b}c");
  expect(R.visible("x\ty\nz")).toBe("x\ty\nz");
  expect(R.visible("\x1b[31mred")).toBe("\\u{1b}[31mred");
  // Everything forgectl's termsafe counts as hidden: default-ignorables, variation selectors,
  // the braille blank, fillers.
  for (const cp of [0x2800, 0xfe00, 0xfe0f, 0xe0100, 0x17b4, 0x17b5, 0x180b, 0x180f, 0x2065, 0xfff0, 0x200b, 0x202e, 0x2066, 0xfeff, 0xad, 0x34f, 0x115f, 0x3164, 0xe0041, 0x2028, 0x2029, 0x1d173, 0xd800]) {
    expect(R.visible(`a${String.fromCodePoint(cp)}b`)).toBe(`a\\u{${cp.toString(16)}}b`);
  }
  expect(R.visible("plain ASCII ~!@#")).toBe("plain ASCII ~!@#");
  // A backslash is doubled, so text can't fake an escape.
  expect(R.visible("\\u{41}")).toBe("\\\\u{41}");
  expect(R.scriptView(detail({ script: "echo \u202eok" }), "")!.lines[0].t).toBe("echo \\u{202e}ok");
});

test("astrolabe-asks: Skip only for a waiting item; Ask only toward a live agent that isn't on a prompt", () => {
  const v = R.scriptView(detail(), "docs-pass")!;
  expect(R.skipArgv(v)).toEqual(["desk", "skip", "17-rotate-token.sh", "--reason", "Skipped from Needs you in Astrolabe", "--json"]);
  expect(R.skipArgv(R.scriptView(detail({}, { state: "running" }), ""))).toBeNull();
  expect(R.askTarget(v, [{ address: "t7", pane: "p3", status: "idle", pane_name: "relay-fix" }])).toEqual({ pane: "p3", name: "relay-fix" });
  expect(R.askTarget(v, [{ address: "t7", pane: "p3", status: "blocked" }])).toBeNull();
  expect(R.askTarget(v, [{ address: "t8", pane: "p3", status: "idle" }])).toBeNull();
});

test("astrolabe-asks: no mod hands `desk run` to exec, and the script detail has no Run (forgectl ADR-0016)", async () => {
  const { readdir } = await import("node:fs/promises");
  const mods = await readdir(here("mods"));
  for (const m of mods) {
    for (const f of await readdir(here(`mods/${m}`)).catch(() => [])) {
      if (!f.endsWith(".js")) continue;
      const src = await readFile(here(`mods/${m}/${f}`), "utf8");
      expect(/["']desk["']\s*,\s*["']run["']/.test(src), `${m}/${f}`).toBe(false);
      expect(/desk run\b[^\n]*--sha/.test(src.replace(/^\s*\/\/.*$/gm, "")), `${m}/${f}`).toBe(false);
      // Every forgectl call in a shipped mod names a literal verb from this list.
      for (const call of src.matchAll(/exec\w*\(\s*["']forgectl["']\s*,\s*([^)]*)/g)) {
        const verb = /^\[\s*["']([a-z-]+)["']\s*,\s*["']([a-z-]+)["']/.exec(call[1].trim());
        const ok = verb && ["attention list", "desk status", "desk asks", "desk tidy"].includes(`${verb[1]} ${verb[2]}`);
        // The Asks detail's Skip passes skipArgv's literal argv.
        const skip = m === "astrolabe-asks" && call[1].trim().startsWith("argv");
        expect(Boolean(ok || skip), `${m}/${f}: exec("forgectl", ${call[1].slice(0, 60)})`).toBe(true);
      }
    }
  }
  const main = await readFile(here("mods/astrolabe-asks/main.js"), "utf8");
  const keys = main.slice(main.indexOf(".on_key_down"), main.indexOf(".child(side)"));
  expect(keys).not.toMatch(/skip|pane\.focus|exec|run\(/);
});

test("a PR row opens the Diff pane beside a terminal in a folder named like its repo", () => {
  const open = { kind: "pr", url: "https://github.com/o/herdr-app/pull/7", repo: "o/herdr-app", n: 7 };
  const panes = [
    { pane: "p1", terminal: "t1", tab: "tab1", cwd: "/w/other", focused: true },
    { pane: "p2", terminal: "t2", tab: "tab2", cwd: "/w/Herdr-App/", focused: false },
    { pane: "p3", tab: "tab1", cwd: "/w/herdr-app", focused: false },
  ];
  const spaces = [{ machine: null, tabs: [{ id: "tab1" }] }, { machine: "mini", tabs: [{ id: "tab2" }] }, { active: true, machine: null, tabs: [{ id: "tab5", active: true }] }];
  // Only a terminal on screen fits: p2 is in a hidden tab.
  expect(R.prPane(open, panes, spaces)).toBeNull();
  const onScreen = panes.map((p) => p.pane === "p2" ? { ...p, focused: true } : { ...p, focused: false });
  expect(R.prPane(open, onScreen, spaces)).toEqual({ direction: "right", pane: "p2", mod: "astrolabe-diff", props: { bare: true, folder: "/w/Herdr-App/", on: "mini", pr: 7, repo: "o/herdr-app" } });
  // The focused fit wins over the first.
  const both = [...panes, { pane: "p4", terminal: "t4", tab: "tab1", cwd: "/x/herdr-app", focused: true }];
  expect(R.prPane(open, both, spaces)?.pane).toBe("p4");
  // Unfocused fits: the one in the tab on screen wins.
  const shown = [...panes, { pane: "p5", terminal: "t5", tab: "tab5", cwd: "/y/herdr-app", focused: false }];
  expect(R.prPane(open, shown, spaces)?.pane).toBe("p5");
  // A pane whose space isn't known yet: its machine is unknown, so no pane.
  expect(R.prPane(open, onScreen, spaces.slice(0, 1))).toBeNull();
  // No fitting terminal, a mod pane in that folder, or a bad row: the browser tab instead.
  expect(R.prPane(open, panes.slice(0, 1), spaces)).toBeNull();
  expect(R.prPane(open, [panes[2]], spaces)).toBeNull();
  expect(R.prPane({ ...open, n: "7" }, panes, spaces)).toBeNull();
  expect(R.prPane({ kind: "url", url: open.url }, panes, spaces)).toBeNull();
  expect(R.prPane(open, null, null)).toBeNull();
});

// FORK(astrolabe-inbox): one attention inbox (Linear CAM-2797). The waiting agents come from
// what the needs-you copy counted, and the needs-you copy's pendingCount is the Asks panel's
// count: the tab bar, the Dock badge, the sidebar row and the panel heading show one number.
test("astrolabe-asks: waiting agents list as rows with a verb, cleaned, from what was counted", () => {
  const now = Date.parse("2026-12-10T12:00:00Z");
  const state = {
    waitingAgents: [
      { pane: "p1", name: "Release notes", reason: "attention", attention: "Which branch should the release cut from?", since: now - 12 * 60000, space: "s2" },
      { pane: "p2", name: "Bump‮ the lockfile", reason: "permission", since: now - 3 * 3600000, space: "gone" },
    ],
  };
  const rows = R.waitingRows(state, [{ id: "s2", name: "beta" }], now);
  expect(rows.map((r) => [r.label, r.title, r.detail, R.rowVerb(r)])).toEqual([
    ["Question", "Which branch should the release cut from?", "Release notes · beta · 12m", "Answer"],
    ["Permission", "Asked to run a command.", "Bump the lockfile · 3h", "Review"],
  ]);
  expect(rows[0].open).toEqual({ kind: "pane", pane: "p1" });
  expect(R.waitingRows(undefined)).toEqual([]);
  // A bad entry is still a row (it was counted), with nothing to open: its verb is drawn quiet.
  const bad = R.waitingRows({ waitingAgents: [{ pane: "bad pane", address: "-x y", name: "a\u202eb" }, null] }, [], now);
  expect(bad.map((r) => [r.detail, r.open])).toEqual([["a b", null], ["agent", null]]);
  expect(R.rowVerb(bad[0])).toBe("Answer");
  expect(R.ageLabel(30 * 1000)).toBe("just now");
  expect(R.ageLabel(13 * 3600000)).toBe("13h");
  expect(R.ageLabel(4 * 24 * 3600000)).toBe("4d");
  // A recap line keeps its status, which picks its dot; anything else is none.
  expect(R.recapLine({ status: "done" }).status).toBe("done");
  expect(R.recapLine({ status: "evil" }).status).toBe("");
});

test("astrolabe-asks: the inbox count is the needs-you copy's pendingCount over the same state", async () => {
  const relayState = {
    needsYou: [{ id: "apr_1", kind: "egress", sessionId: "ses_1" }, { id: "apr_1", kind: "egress", sessionId: "ses_9" }, { id: "apr_2", kind: "tool" }],
    forms: [{ id: "frm_1", sessionId: "ses_2", title: "Pick a branch" }],
  };
  const herdrAgents = [
    { address: "t1", pane: "p1", status: "blocked", reason: "question", since: 1, title: "Release notes" },
    { address: "t2", pane: "p2", status: "working" },
    // Blocked behind a relay approval it already has: counted once, as the approval.
    { address: "t3", pane: "p3", status: "blocked", sessionId: "ses_1" },
    // No pane: still counted, and still listed (by its terminal address).
    { address: "t4", status: "blocked" },
  ];
  const tree = { id: "root", children: [{ id: "asks", content: { mod: "astrolabe-asks" } }] };
  // Only the question its asker needs now counts: a ready PR, a staged script and an optional question are listed, not counted.
  const at = new Date().toISOString();
  const raw = JSON.parse(answer([pr(1, { at }), desk(2, { at }), { key: key(3), kind: "ask", text: "x", bucket: "now", at }, { key: key(4), kind: "ask", text: "y", bucket: "optional", at }])).rows;
  const listed = R.arrange(R.asksFrom(raw)).blocking;
  const published: Record<string, any> = {};
  const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], {
    agents: () => herdrAgents, layout: () => tree, shared: (k: string) => (k === "astrolabe.asks" ? { raw, count: R.countRows(raw) } : undefined),
    setShared: (k: string, v: unknown) => { published[k] = v; }, setBadge: () => null, notify: () => null, props: () => ({ background: true }), openCount: RV.openCount, paneReviews: RV.paneReviews,
  });
  const c = new NeedsYou();
  c.role = "background";
  c.raw = JSON.stringify(relayState);
  c.snapshot = relayState;
  c.publish();
  const state = published["astrolabe.state"];
  const n = R.inboxCount(R.relayAsks(state), R.waitingRows(state, []), listed);
  expect(state.pendingCount).toBe(n);
  // Two approvals, one form, two waiting agents, the one blocking question.
  expect(n).toBe(6);
  expect(R.waitingRows(state, []).map((r) => r.open)).toEqual([{ kind: "pane", pane: "p1" }, { kind: "pane", terminal: "t4" }]);
  // FORK(review-items): the review items waiting on the person count once, on both sides.
  const reviews = [
    { key: "/r\na", dir: "/r", terminal: "t1", waiting: true, id: "a", state: "open", kind: "plan", ask: "approval", urgency: "blocking", title: "A", file: "/r/a.md", raisedMs: 1, expiresMs: null },
    { key: "/r\nb", dir: "/r", terminal: "t1", waiting: true, id: "b", state: "answered", kind: "slate", ask: "taste", urgency: "soon", title: "B", file: "/r/b.md", raisedMs: 2, expiresMs: null },
    // Open, but its session goes on without it: listed, never counted, on both sides.
    { key: "/r\nc", dir: "/r", terminal: "t1", waiting: true, id: "c", state: "open", kind: "plan", ask: "approval", urgency: "fyi", title: "C", file: "/r/c.md", raisedMs: 3, expiresMs: null },
  ];
  c.reviews = reviews;
  c.published = null;
  c.publish();
  expect(published["astrolabe.state"].pendingCount).toBe(R.inboxCount(R.relayAsks(state), R.waitingRows(state, []), listed, R.reviewRows({ rows: reviews })));
  expect(published["astrolabe.state"].pendingCount).toBe(7);
  c.reviews = [];
  // Off the astrolabe layout the needs-you pane is the list, with no forgectl rows in it.
  tree.children = [];
  c.published = null;
  c.publish();
  expect(published["astrolabe.state"].pendingCount).toBe(5);
  // There the needs-you pane lists the review items and nothing says "to look at", so each open one counts.
  c.reviews = reviews;
  c.published = null;
  c.publish();
  expect(published["astrolabe.state"].pendingCount).toBe(7);
});

test("review items: off the astrolabe layout the agents needs-you pane lists the open ones, checked again", async () => {
  const rows = RV.paneReviews({ rows: [
    { dir: "/r", id: "plan-1", terminal: "t1", state: "open", kind: "plan", urgency: "blocking", title: "Retry", file: "/r/plan-1/plan.md", raisedMs: 5 },
    { dir: "/r", id: "sent", state: "answered", kind: "plan", file: "/r/x.md" },
    // Any mod can write shared state: a relative folder, a bad id, an unknown kind, a ".." file,
    // another machine's terminal and a duplicate are dropped or emptied.
    { dir: "r", id: "x", state: "open", kind: "plan" },
    { dir: "/r", id: "Bad_Id", state: "open", kind: "plan" },
    { dir: "/r", id: "y", state: "open", kind: "memo" },
    { dir: "/r", id: "z", terminal: "vps/t9", state: "open", kind: "slate", file: "/r/../etc/x" },
    { dir: "/r", id: "plan-1", state: "open", kind: "plan" },
  ] });
  expect(rows.map((r: any) => [r.id, r.kind, r.file, r.terminal, r.blocking])).toEqual([
    ["plan-1", "plan", "/r/plan-1/plan.md", "t1", true],
    ["z", "slate", null, null, false],
  ]);
  // The agents mod's needs-you pane, which lists them, checks them the same way (one count).
  const source = (await readFile(here("shared/agents-fork.js"), "utf8")).replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  const runs: unknown[] = [];
  let tree: any = { id: "root", children: [] };
  const value = { rows: [
    { dir: "/r", id: "plan-1", terminal: "t1", state: "open", kind: "plan", urgency: "blocking", title: "Retry", file: "/r/plan-1/plan.md", raisedMs: 5 },
    { dir: "/r", id: "sent", state: "answered", kind: "plan", file: "/r/x.md" },
    { dir: "r", id: "x", state: "open", kind: "plan" },
    { dir: "/r", id: "Bad_Id", state: "open", kind: "plan" },
    { dir: "/r", id: "y", state: "open", kind: "memo" },
    { dir: "/r", id: "z", terminal: "vps/t9", state: "open", kind: "slate", file: "/r/../etc/x", title: "a\u202eb" },
    { dir: "/r", id: "plan-1", state: "open", kind: "plan" },
  ] };
  const stubs = {
    div: () => ({}), h_flex: () => ({}), v_flex: () => ({}), approvalCard: () => ({}), props: () => ({ view: "needs-you" }),
    shared: (k: string) => (k === "astrolabe.reviews" ? value : undefined), layout: () => tree,
    agents: () => [{ address: "t1", pane: "p1" }], run: (c: string, a: unknown) => runs.push([c, a]),
  };
  const F = new Function(...Object.keys(stubs), source + "; return { openReviews, reviewGroup, openReview };")(...Object.values(stubs));
  const pick = (r: any) => [r.key, r.file, r.terminal, r.blocking, r.title];
  expect(F.openReviews(value).map(pick)).toEqual(RV.paneReviews(value).map((r: any) => pick({ ...r, title: r.title || r.id })));
  expect(F.reviewGroup()?.members.map((m: any) => m.id)).toEqual(["plan-1", "z"]);
  // Review opens the file untrusted, beside the session's pane, naming the item.
  F.openReview(F.openReviews(value)[0]);
  expect(runs).toEqual([["pane.split", { direction: "right", pane: "p1", mod: "astrolabe-doc", props: { file: "/r/plan-1/plan.md", untrusted: true, review_dir: "/r", review_id: "plan-1", agent: "t1" } }]]);
  // A slate opens in the Decisions pane on the item, which reads and answers it itself.
  F.openReview(F.openReviews(value)[1]);
  expect(runs[1]).toEqual(["pane.split", { direction: "right", mod: "decisions", props: { review_dir: "/r", review_id: "z", review_waiting: true } }]);
  // A row whose folder read failed (waiting false) tells the pane, so its answer skips the wait check.
  F.openReview(F.openReviews({ rows: [{ dir: "/r", id: "z", state: "open", kind: "slate", waiting: false }] })[0]);
  expect(runs[2]).toEqual(["pane.split", { direction: "right", mod: "decisions", props: { review_dir: "/r", review_id: "z", review_waiting: false } }]);
  // A row with no waiting field counts as waiting.
  expect(F.openReviews({ rows: [{ dir: "/r", id: "z", state: "open", kind: "slate" }] })[0].waiting).toBe(true);
  // Where the Asks panel lists them, this pane doesn't.
  tree = { id: "root", children: [{ id: "asks", content: { mod: "astrolabe-asks" } }] };
  expect(F.reviewGroup()).toBeNull();
});

test("astrolabe-asks: each poll publishes the count and every listed row, a failed one from the rows it kept", async () => {
  const kept: Record<string, any> = {};
  let answered: unknown = { code: 0, stdout: "" };
  const { Asks } = await load("astrolabe-asks", ["Asks"], {
    ...R, layout: () => ({ id: "root", children: [] }), window: () => ({ visible: true }), exec: async () => answered,
    shared: (k: string) => kept[k], setShared: (k: string, v: unknown) => { kept[k] = v; },
  });
  const c = new Asks();
  const at = new Date().toISOString();
  answered = { code: 0, stdout: answer([pr(1, { at }), desk(2, { at }), { key: key(3), kind: "ask", text: "x", bucket: "now", at }]) };
  await c.poll(true);
  expect(kept["astrolabe.asks"]).toMatchObject({ count: 1, listed: 3, failure: null });
  answered = { code: 1, stdout: "" };
  await c.poll(true);
  expect(kept["astrolabe.asks"]).toMatchObject({ count: 1, listed: 3, sources: null, failure: "it exited 1" });
});

test("astrolabe-asks: the background copy publishes the panel's own count, and tidies once an hour only where the list shows", async () => {
  const kept: Record<string, any> = {};
  const timers = new Map<number, () => unknown>();
  const ran: string[][] = [];
  let tree: any = { id: "root", children: [{ id: "asks" }] };
  const at = new Date().toISOString();
  const rows = answer([pr(1, { at }), { key: key(2), kind: "ask", text: "q", bucket: "optional", at }]);
  const { Asks, TIDY_MS } = await load("astrolabe-asks", ["Asks", "TIDY_MS"], {
    ...R, layout: () => tree, window: () => ({ visible: true }), checking: () => false, props: () => ({ background: true }),
    nextCommand: () => new Promise(() => {}), ScrollHandle: { new: () => ({}) }, agents: () => [], settings: () => ({}), spaces: () => [], theme: () => ({}),
    exec: async (_: string, argv: string[]) => { ran.push(argv); return argv[1] === "tidy" ? { code: 0, stdout: '{"withdrawn":[{"ask":"ask-1"}],"waiting":0,"unread":[]}' } : { code: 0, stdout: rows }; },
    shared: (k: string) => kept[k], setShared: (k: string, v: unknown) => { kept[k] = v; },
  });
  const c = new Asks();
  c.init(undefined, { spawn: (f: (cx: unknown) => unknown) => void f({ notify() {} }), timer: { every: (ms: number, f: () => unknown) => timers.set(ms, f), after() {} } });
  await new Promise((r) => setTimeout(r, 0));
  // The optional question folds, so it is in no count: what the badge reads is what the panel says.
  expect(kept["astrolabe.asks"].count).toBe(R.countRows(kept["astrolabe.asks"].raw));
  expect(kept["astrolabe.asks"].count).toBeLessThan(2);
  expect(TIDY_MS).toBe(3600000);
  ran.length = 0;
  timers.get(TIDY_MS)!();
  await new Promise((r) => setTimeout(r, 0));
  // One was withdrawn, so the list is read again.
  expect(ran).toEqual([["desk", "tidy", "--json"], ["attention", "list", "--json"]]);
  tree = { id: "root", children: [] };
  ran.length = 0;
  timers.get(TIDY_MS)!();
  await new Promise((r) => setTimeout(r, 0));
  expect(ran).toEqual([]);
});

test("astrolabe-asks: the jump opens the panel when only its forgectl rows wait, never 'Nothing needs you' under a count", async () => {
  const runs: unknown[] = [];
  const toasts: unknown[] = [];
  let tree: any = { id: "root", children: [{ id: "asks", content: { mod: "astrolabe-asks" } }] };
  // Nothing is stopped, two rows are listed: "2 can wait" on the sidebar.
  const asks = { count: 0, listed: 2 };
  let waitingNow: any[] = [];
  const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], {
    agents: () => waitingNow, layout: () => tree, shared: (k: string) => (k === "astrolabe.asks" ? asks : undefined),
    run: (c: string, a: unknown) => runs.push([c, a]), notify: (n: unknown) => toasts.push(n), openCount: RV.openCount, paneReviews: RV.paneReviews,
  });
  const c = new NeedsYou();
  c.raw = "{}";
  c.snapshot = { needsYou: [], forms: [] };
  c.jumpToOldest({ timer: { after() {} } });
  expect(runs).toEqual([["astrolabe-asks.show", {}]]);
  // A waiting agent goes before a review item that stops nothing; with no agent, the item opens the panel.
  c.reviews = [{ dir: "/r", id: "a", state: "open", kind: "plan", urgency: "fyi", title: "A" }];
  asks.listed = 0;
  waitingNow = [{ address: "t1", pane: "p1", status: "blocked", since: 1 }];
  c.jumpToOldest({ timer: { after() {} } });
  expect((runs.pop() as unknown[])[0]).not.toBe("astrolabe-asks.show");
  waitingNow = [];
  c.jumpToOldest({ timer: { after() {} } });
  expect(runs.pop()).toEqual(["astrolabe-asks.show", {}]);
  expect(toasts).toEqual([]);
  c.reviews = [];
  // The same item on a layout without Asks: its badge counts it, so the jump opens the needs-you pane.
  const opened: unknown[] = [];
  c.openPane = (cx: unknown) => opened.push(cx);
  tree = { id: "root", children: [] };
  c.reviews = [{ dir: "/r", id: "a", state: "open", kind: "plan", urgency: "fyi", title: "A" }];
  c.jumpToOldest({ timer: { after() {} } });
  expect(opened.length).toBe(1);
  expect(toasts).toEqual([]);
  c.reviews = [];
  // No Asks on this layout: its rows aren't counted, and nothing needs you.
  c.jumpToOldest({ timer: { after() {} } });
  expect(runs.length).toBe(1);
  expect(toasts).toEqual([{ title: "Needs you", body: "Nothing needs you.", level: "info" }]);
});

// FORK(review-items): review items a session raised (docs/fork/review-items.md). The background
// needs-you copy reads every folder a live terminal's `review_dir` label names; the panel lists
// them under the three questions and answers them only through reviewAnswer.
test("review items: one folder per review_dir label on this computer, absolute paths only", () => {
  const list = [
    { address: "t1", state: "live", labels: { review_dir: "/work/a/review" } },
    { address: "t2", state: "exited", labels: { review_dir: "/work/b/review" } },
    // Another machine's terminal: its files aren't here.
    { address: "vps/t3", state: "live", labels: { review_dir: "/work/c/review" } },
    { address: "t4", state: "live", labels: { review_dir: "relative/review" } },
    { address: "t5", state: "live", labels: {} },
    // Two terminals name one folder: the live one decides that the session waits.
    { address: "t6", state: "exited", labels: { review_dir: "/work/d" } },
    { address: "t7", state: "live", labels: { review_dir: "/work/d" } },
    null,
  ];
  expect(RV.reviewDirs(list)).toEqual([
    { dir: "/work/a/review", terminal: "t1", waiting: true },
    { dir: "/work/b/review", terminal: "t2", waiting: false },
    { dir: "/work/d", terminal: "t7", waiting: true },
  ]);
  const many = Array.from({ length: 40 }, (_, i) => ({ address: `t${i}`, state: "live", labels: { review_dir: `/r/${String(i).padStart(2, "0")}` } }));
  expect(RV.reviewDirs(many).length).toBe(RV.MAX_DIRS);
  expect(RV.reviewDirs(undefined)).toEqual([]);
});

test("review items: closed and refused rows go, a delivered one lingers as Sent, waiting ones sort first", () => {
  const at = { dir: "/r", terminal: "t1", waiting: true };
  const scan = { rows: [
    { folder: "a", id: "a", state: "open", kind: "plan", ask: "approval", urgency: "soon", title: "A", file: "/r/a.md", raisedMs: 300 },
    { folder: "b", id: "b", state: "open", kind: "risk", ask: "approval", urgency: "blocking", title: "B", raisedMs: 400 },
    { folder: "c", id: "c", state: "closed", kind: "plan", title: "C" },
    { folder: "d", state: "refused", why: "item.json is not a JSON object" },
    { folder: "e", id: "e", state: "delivered", kind: "slate", ask: "taste", title: "E", raisedMs: 100 },
    { folder: "f", id: "f", state: "superseded", kind: "plan", ask: "approval", title: "F", raisedMs: 200 },
    { folder: "g", id: "g", state: "open", kind: "nope", title: "G" },
  ] };
  const seen = new Map();
  const rows = RV.sortRows(RV.rowsOf(scan, at, 1000, seen));
  expect(rows.map((r) => `${r.id}:${r.state}`)).toEqual(["b:open", "a:open", "f:superseded", "e:delivered"]);
  expect(RV.openCount(rows)).toBe(2);
  // Five minutes after it was first seen delivered, it drops out.
  expect(RV.rowsOf(scan, at, 1000 + RV.SENT_LINGER_MS + 1, seen).map((r) => r.id)).toEqual(["a", "b", "f"]);
});

test("review items: a folder that can't be read keeps its last rows; a folder gone is forgotten", async () => {
  const seen = new Map([["/gone\nx", 1]]);
  const good = { rows: [{ id: "a", state: "open", kind: "plan", ask: "approval", urgency: "soon", title: "A", raisedMs: 1 }] };
  // Since the last read a second terminal named /bad, so it has no owner now.
  const dirs = [{ dir: "/ok", terminal: "t1", waiting: true }, { dir: "/bad", terminal: null, waiting: false }];
  const last = new Map([["/bad", [{ key: "/bad\nold", terminal: "t2", waiting: true }]]]);
  const read = async (dir: string) => { if (dir === "/bad") throw new Error("no"); return good; };
  const out = await RV.scanAll(dirs, read, last, 5, seen);
  expect(out.get("/ok")?.map((r: any) => r.id)).toEqual(["a"]);
  expect(out.get("/bad")).toEqual([{ key: "/bad\nold", terminal: null, waiting: false }]);
  expect(seen.has("/gone\nx")).toBe(false);
});

test("review items: panel rows are cleaned and checked, since any mod can write shared state", () => {
  const now = 10 * 60000;
  const rows = R.reviewRows({ rows: [
    { dir: "/r", id: "retry-plan", terminal: "t1", waiting: true, state: "open", kind: "plan", ask: "approval", urgency: "blocking", title: "Retry the token‮ refresh", file: "/r/plan.md", raisedMs: now - 2 * 60000 },
    { dir: "/r", id: "calls", terminal: "t1", waiting: true, state: "open", kind: "slate", ask: "nope", urgency: "soon", title: "3 calls", file: "/r/../etc/x", raisedMs: now - 5 * 60000 },
    { dir: "/r", id: "old", terminal: "t1", waiting: true, state: "superseded", kind: "plan", ask: "approval", title: "Split the parser", file: "/r/p.md", raisedMs: now },
    { dir: "/r", id: "sent", terminal: "t1", waiting: true, state: "answered", kind: "plan", ask: "approval", title: "Add the retry flag", file: "/r/q.md", raisedMs: now },
    // Malformed: relative folder, bad id, unknown kind, unknown state, a duplicate.
    { dir: "r", id: "x", state: "open", kind: "plan" },
    { dir: "/r", id: "Bad_Id", state: "open", kind: "plan" },
    { dir: "/r", id: "y", state: "open", kind: "memo" },
    { dir: "/r", id: "z", state: "closed", kind: "plan" },
    { dir: "/r", id: "retry-plan", state: "open", kind: "plan" },
  ] }, new Map([["t1", "login fix"]]), now);
  expect(rows.map((r) => [r.label, r.title, r.state, r.blocking, r.detail])).toEqual([
    ["Plan", "Retry the token refresh", "open", true, "login fix · the session waits for this · 2m"],
    ["Questions", "3 calls", "open", false, "login fix · 5m"],
    ["Plan", "Split the parser", "superseded", false, "login fix · it changed after it was raised · an old answer won't count · just now"],
    ["Plan", "Add the retry flag", "answered", false, "login fix · sent · the session gets it on its next turn · just now"],
  ]);
  // A file path with `..` is dropped: the row's verb is drawn quiet.
  expect(rows[1].review.file).toBeNull();
  expect(R.openReviews(rows).length).toBe(2);
  expect(R.changedReviews(rows).map((r) => R.REVIEW_CHIPS[r.state])).toEqual(["Changed", "Sent"]);
  expect(rows.map((r) => R.reviewVerb(r))).toEqual(["Review plan", "Review", "Review plan", "Review plan"]);
  // Approve is a fast path on a waiting plan or risk call; Clear never on an answered one.
  expect(rows.map((r) => [R.canApprove(r), R.canClear(r)])).toEqual([[true, true], [false, true], [false, true], [false, false]]);
  expect(R.reviewRows(undefined)).toEqual([]);
  // Only a review item its session can't go on without counts; the other open ones are listed.
  expect(R.inboxCount(R.relayAsks(undefined), [], [], rows)).toBe(rows.filter((r) => r.state === "open" && r.blocking).length);
  expect(R.inboxCount(R.relayAsks(undefined), [], [], [{ state: "open", blocking: true }, { state: "open", blocking: false }])).toBe(1);
});

test("review items: keys can't collide, a shared folder names no agent, a stuck row has no Clear", () => {
  // `/a-b` + `c` and `/a` + `b-c` are two items.
  const rows = R.reviewRows({ rows: [
    { dir: "/a-b", id: "c", state: "open", kind: "plan" },
    { dir: "/a", id: "b-c", state: "open", kind: "plan" },
    { dir: "/a", id: "s", state: "stuck", kind: "plan" },
    { dir: "/a", id: "r", state: "open", kind: "risk" },
    // A Windows share or a backslash `..` is not a file to open.
    { dir: "/a", id: "w", state: "open", kind: "plan", file: "/\\host\\share\\x.md" },
    { dir: "/a", id: "x", state: "open", kind: "plan", file: "/a\\..\\..\\x.md" },
  ] });
  expect(rows.map((r) => r.key)).toEqual(["review:c@/a-b", "review:b-c@/a", "review:s@/a", "review:r@/a", "review:w@/a", "review:x@/a"]);
  expect(R.canClear(rows[2])).toBe(false);
  // Approve is a plan's fast path only: a risk call is read first.
  expect(R.canApprove(rows[3])).toBe(false);
  expect([rows[4].review.file, rows[5].review.file]).toEqual([null, null]);
  // What this panel just answered shows as Sent, before the next read.
  const after = R.reviewRows({ rows: [{ dir: "/a", id: "b-c", state: "open", kind: "plan" }, { dir: "/a", id: "r", state: "open", kind: "risk" }] }, new Map(), Date.now(), new Set(["review:b-c@/a"]));
  expect(after.map((r) => [r.key, r.state])).toEqual([["review:b-c@/a", "answered"], ["review:r@/a", "open"]]);
  // A hidden character the reader refuses is cleaned out of a forged title too.
  expect(R.reviewRows({ rows: [{ dir: "/a", id: "t", state: "open", kind: "plan", title: "A\u180b\u2800B" }] })[0].title).toBe("A B");
  // Two live terminals name one folder: neither gets the Doc pane's notes.
  expect(RV.reviewDirs([
    { address: "t1", state: "live", labels: { review_dir: "/d" } },
    { address: "t2", state: "live", labels: { review_dir: "/d" } },
  ])).toEqual([{ dir: "/d", terminal: null, waiting: true }]);
});

test("review items: what can time out is listed first and never folds, and files open untrusted", async () => {
  const src = await readFile(here("mods/astrolabe-asks/main.js"), "utf8");
  const tray = await readFile(here("mods/astrolabe-asks/tray.js"), "utf8");
  // What waits comes before everything else, and only `later` and Parked fold.
  const needs = tray.slice(tray.indexOf("  needs(t, inbox, parked, above = 0) {"), tray.indexOf("  empty(t, says, more) {"));
  const order = ["of relay.approvals) add(", "groups.hot.forEach(addItem)", "groups.rest.forEach(addItem)", "later.forEach(addItem)", "groups.changed.forEach(addItem)"].map((x) => needs.indexOf(x));
  expect(order).toEqual([...order].sort((a, b) => a - b));
  expect(Math.min(...order)).toBeGreaterThan(0);
  // A review file opens in the Doc pane with images and raw HTML off.
  expect(src).toContain("untrusted: true");
  const doc = await readFile(here("mods/astrolabe-doc/main.js"), "utf8");
  expect(doc).toContain('read.text.replace(/!(?=\\[)/g, "!\\u2060")');
  expect(doc).toContain("if (this.untrusted) view = view.raw_html(false);");
  // An open row can be cleared, like the card.
  expect(src).not.toContain("done && canClear(r)");
  // Open beside keeps the pane's own say; a Folio file is untrusted in any pane.
  expect(doc).toContain("on: this.on, untrusted: this.wary } });");
});

// FORK(astrolabe-actions): Clear tells the session, so the background copy waits 8 s with Undo first.
test("review items: Clear waits 8 s with Undo, then closes the item once", async () => {
  const wrote: unknown[] = [];
  const toasts: any[] = [];
  const timers: Array<() => void> = [];
  const shown: Record<string, any> = {};
  let listed = [{ id: "a", state: "open", kind: "plan", urgency: "blocking", title: "A" }, { id: "b", state: "answered", kind: "plan", title: "B" }];
  let refuse: string | null = null;
  let held: Promise<void> | null = null;
  const { NeedsYou, commandAction } = await load("astrolabe-needs-you", ["NeedsYou", "commandAction"], {
    ...RV, agents: () => [], layout: () => null, shared: () => undefined, setBadge: () => null, notify: (n: any) => toasts.push(n),
    setShared: (k: string, v: unknown) => { shown[k] = v; }, terminals: () => [{ address: "t1", state: "live", labels: { review_dir: "/r" } }],
    reviewItems: async () => { const rows = listed; await held; return { rows, more: false }; },
    reviewAnswer: async (...a: unknown[]) => { if (refuse) throw new Error(refuse); c.keep(`review:${a[1]}@/r`); wrote.push(a); }, // Undo is too late here
  });
  expect([commandAction("clear:review:a@/r"), commandAction("keep:review:a@/r")]).toEqual(["clear", "keep"]);
  const c = Object.assign(new NeedsYou(), { role: "background", raw: "{}", snapshot: null, reviews: [], reviewsByDir: new Map(), reviewsSeen: new Map(), clearing: new Map() });
  const cx = { timer: { after: (ms: number, f: () => void) => { expect(ms).toBe(8000); timers.push(f); } } };
  const settle = () => new Promise((done) => setTimeout(done, 5));
  const rows = () => R.reviewRows(shown["astrolabe.reviews"]).map((r) => [r.key, r.clearing]);
  const waiting = () => R.inboxCount(R.relayAsks(null), [], [], R.reviewRows(shown["astrolabe.reviews"]));
  await c.scanReviews();
  expect(waiting()).toBe(1);
  // An unknown item, or one already answered, is not cleared.
  c.clear("review:zz@/r", cx);
  c.clear("review:b@/r", cx);
  expect(timers).toEqual([]);
  // Undo writes nothing, and the old wait does nothing later.
  c.clear("review:a@/r", cx);
  expect(rows()[0]).toEqual(["review:a@/r", "undo"]);
  expect([waiting(), RV.paneReviews(shown["astrolabe.reviews"]).length]).toEqual([0, 0]);
  c.keep("review:a@/r");
  expect([rows()[0][1], waiting()]).toEqual([null, 1]);
  c.clear("review:a@/r", cx);
  timers[0]();
  await settle();
  expect([wrote, rows()[0][1]]).toEqual([[], "undo"]);
  // A refusal puts the item back and says so until it is dismissed, with Try again.
  refuse = "the folder is gone";
  timers[1]();
  await settle();
  expect(rows()[0][1]).toBeNull();
  expect(toasts).toMatchObject([{ title: "A wasn't cleared", body: "the folder is gone. Click to try again.", verb: "Try again", action: { name: "astrolabe-needs-you.clear:review:a@/r" } }]);
  // Left alone, it is closed once and gone, though the next read still lists it.
  refuse = null;
  c.clear("review:a@/r", cx);
  c.clear("review:a@/r", cx);
  expect(timers.length).toBe(3);
  timers[2]();
  await settle();
  expect(wrote).toEqual([["/r", "a", "closed", { reason: "dismissed" }, { waiting: true }]]);
  expect(rows().map((r) => r[0])).toEqual(["review:b@/r"]);
  // Answered somewhere else during the wait: nothing is written over it.
  listed = [{ id: "c", state: "open", kind: "risk", title: "C" }];
  await c.scanReviews();
  c.clear("review:c@/r", cx);
  listed = [{ ...listed[0], state: "answered" }];
  await c.scanReviews();
  timers[3]();
  await settle();
  expect([wrote.length, toasts.length, rows()]).toEqual([1, 1, [["review:c@/r", null]]]);
  // Raised anew under the same id: that one was never seen, so it stays.
  listed = [{ id: "d", state: "open", kind: "risk", title: "D", raisedMs: 5 } as any];
  await c.scanReviews();
  c.clear("review:d@/r", cx);
  listed = [{ ...listed[0], raisedMs: 9 } as any];
  timers[4]();
  await settle();
  expect([wrote.length, rows()]).toEqual([1, [["review:d@/r", null]]]);
  // The same while another read is going on: the wait's end reads again after it.
  c.clear("review:d@/r", cx);
  let open: () => void = () => {};
  held = new Promise<void>((done) => { open = done; });
  void c.scanReviews();
  held = null;
  timers[5]();
  listed = [{ ...listed[0], raisedMs: 12 } as any];
  open();
  await settle();
  expect([wrote.length, toasts.length, rows()]).toEqual([1, 1, [["review:d@/r", null]]]);
  // Refused because it was answered a moment ago: no failure to dismiss.
  c.clear("review:d@/r", cx);
  refuse = "the item is already answered";
  const read = c.scanReviews;
  c.scanReviews = async function () { await read.call(this); listed = [{ ...listed[0], state: "answered" }]; };
  timers[6]();
  await settle();
  expect([toasts.length, rows()]).toEqual([1, [["review:d@/r", null]]]);
});

// FORK(ask-answer): a desk question answered in its row, through the app's askAnswer.
test("astrolabe-asks: the open question draws only that ask, with its text made safe and its links named by host", () => {
  const id = "ask-1a2b3c4d";
  const parsed = {
    ask: { id, at: "2026-12-20T10:00:00Z", title: "Rename the key", from: "cos\u202e-test", steps: "1. Open **Settings**\r\n2. See ![x](https://t.example/p.png)\u200b\u001b[31m",
      links: [{ label: "Settings", url: "https://example.com/keys" }, { url: "javascript:alert(1)" }, { url: "https://github.com@evil.example/" }, { label: "Bank", url: "https://ex\u0430mple.com/" }],
      allow: ["done", "reply", "rm"] },
    state: "open",
  };
  const v = R.askView(parsed, id)!;
  expect(v).toMatchObject({ id, from: "cos -test", open: true, at: Date.parse("2026-12-20T10:00:00Z") });
  expect(v.steps).toBe("1. Open **Settings**\n2. See !\u2060[x](https://t.example/p.png)  [31m");
  expect(v.links).toEqual([{ label: "Settings", host: "example.com", url: "https://example.com/keys" }, { label: "Bank", host: "xn--exmple-4nf.com", url: "https://xn--exmple-4nf.com/" }]);
  expect([...v.allow]).toEqual(["done", "reply"]);
  expect(R.askView(parsed, "ask-other")).toBeNull();
  expect(R.askView({ ...parsed, state: "answered" }, id)!.open).toBe(false);
  expect(R.askView({ ...parsed, state: "snoozed" }, id)!.open).toBe(true);
  expect(R.askView(null, id)).toBeNull();
});

test("astrolabe-asks: the box sends only what the question takes", () => {
  const all = new Set(["done", "reply", "link", "snooze"]);
  expect(R.typedAnswer("  use staging ", all)).toEqual({ kind: "reply", value: "use staging" });
  expect(R.typedAnswer("https://example.com/a", all)).toEqual({ kind: "link", value: "https://example.com/a" });
  expect(R.typedAnswer("see https://example.com/a", all)).toEqual({ kind: "reply", value: "see https://example.com/a" });
  expect(R.typedAnswer("https://example.com/a", new Set(["reply"]))).toEqual({ kind: "reply", value: "https://example.com/a" });
  expect(R.typedAnswer("hello", new Set(["link"]))).toBeNull();
  expect(R.typedAnswer("   ", all)).toBeNull();
  expect(R.answerHint(all)).toBe("Type your answer or paste a link.");
  expect(R.answerHint(new Set(["link"]))).toBe("It wants a link back.");
  expect(R.answerHint(new Set(["done", "snooze"]))).toBeNull();
});

test("astrolabe-asks: an answer counts only when forgectl's record says so", () => {
  const id = "ask-1a2b3c4d";
  const out = (o: object) => ({ code: 0, stdout: JSON.stringify({ response: { ask: id }, ...o }), stderr: "" });
  expect(R.answerResult(out({}), id)).toEqual({ ok: true, unheard: false });
  expect(R.answerResult(out({ notify_error: "no such terminal" }), id)).toEqual({ ok: true, unheard: true });
  expect(R.answerResult(out({}), "ask-other").ok).toBe(false);
  expect(R.answerResult({ code: 0, stdout: "{}", stderr: "" }, id).ok).toBe(false);
  expect(R.answerResult({ code: 1, stdout: "", stderr: '{"error":"desk respond: ask: already answered or withdrawn: ask-1a2b3c4d","code":"failed"}' }, id)).toEqual({ ok: false, why: "desk respond: ask: already answered or withdrawn: ask-1a2b3c4d" });
  expect(R.answerResult({ code: 127, stdout: "", stderr: "env: forgectl: No such file or directory" }, id)).toEqual({ ok: false, why: "forgectl isn't installed where Astrolabe looks." });
  expect(R.answerResult({ code: 4, stdout: "", stderr: "" }, id)).toEqual({ ok: false, why: "forgectl exited 4." });
});

test("astrolabe-asks: tidy counts what closed, even when forgectl could not read every pull request", () => {
  expect(R.tidied({ code: 0, stdout: '{"withdrawn":[{"ask":"ask-1"}],"waiting":2,"unread":[]}' })).toBe(1);
  expect(R.tidied({ code: 1, stdout: '{"withdrawn":[{"ask":"ask-1"},{"ask":"ask-2"}],"waiting":0,"unread":["a/b#1"]}' })).toBe(2);
  expect(R.tidied({ code: 2, stdout: "", stderr: '{"error":"unknown command \\"tidy\\""}' })).toBe(0);
  expect(R.tidied({ code: 0, stdout: '{"withdrawn":"x"}' })).toBe(0);
  expect(R.tidied(null)).toBe(0);
});

test("astrolabe-asks: a question is answered only by a click or Enter in its box, and only from this mod", async () => {
  const src = (await readFile(here("mods/astrolabe-asks/main.js"), "utf8")).replace(/^\s*\/\/.*$/gm, "");
  // One place calls it, and what reaches it is the answer method, called from the buttons and the box.
  expect(src.match(/askAnswer\(/g)?.length).toBe(2);
  expect(src.match(/this\.answer\(/g)?.length).toBe(2);
  const { readdir } = await import("node:fs/promises");
  for (const m of await readdir(here("mods"))) {
    if (m === "astrolabe-asks") continue;
    for (const f of await readdir(here(`mods/${m}`)).catch(() => [])) {
      if (f.endsWith(".js")) expect(/\baskAnswer/.test(await readFile(here(`mods/${m}/${f}`), "utf8")), `${m}/${f}`).toBe(false);
    }
  }
  // The app holds the same line, and marks the answer as the app's.
  const host = await readFile(new URL("../../src/fork/ask_host.rs", import.meta.url), "utf8");
  expect(host).toContain('const MOD: &str = "astrolabe-asks";');
  expect(host).toContain('"desk", "respond", "--via", "app", "--json", "--"');
});

test("astrolabe-asks: a markdown link inside steps shows its validated host before opening", async () => {
  expect(R.askLinkConfirm("https://example.com/keys")).toEqual({ host: "example.com", url: "https://example.com/keys", prompt: "Open example.com?" });
  expect(R.askLinkConfirm("http://example.com:8080/a")).toEqual({ host: "example.com:8080", url: "http://example.com:8080/a", prompt: "Open example.com:8080?" });
  // Homograph hosts are shown in punycode as URL gives them.
  expect(R.askLinkConfirm("https://ex\u0430mple.com/login")).toEqual({ host: "xn--exmple-4nf.com", url: "https://xn--exmple-4nf.com/login", prompt: "Open xn--exmple-4nf.com?" });
  for (const bad of ["javascript:alert(1)", "https://github.com@evil.example/", "file:///etc/passwd", "", null, undefined]) {
    expect(R.askLinkConfirm(bad)).toBeNull();
  }
  const src = await readFile(here("mods/astrolabe-asks/main.js"), "utf8");
  const click = src.slice(src.indexOf(".on_link_click("), src.indexOf('ask-link-confirm'));
  expect(click).toContain("askLinkConfirm(url)");
  expect(click).not.toContain("browser.open");
  expect(src).toContain('this.button(t, "ask-link-open", "Open"');
  expect(src).toContain('this.quietButton(t, "ask-link-cancel", "Cancel"');
});

test("the tray opens on Parked over a script's detail, and only turns the page of an open tray", async () => {
  const store: Record<string, any> = {}, calls: string[] = [];
  let n = 0;
  const { togglePanel, openScript } = await load("astrolabe-asks", ["togglePanel", "openScript"], {
    shared: (k: string) => store[k], setShared: (k: string, v: unknown) => { store[k] = v; }, settings: () => ({}), layout: () => null,
    openOverlay: () => { calls.push("open"); return `o${++n}`; }, closeOverlay: (id: string) => { calls.push(`close ${id}`); }, run: () => {},
    TRAY_W: 1, TRAY_H: 1,
  });
  const OPEN = "astrolabe.asks.open";
  openScript("rotate.sh");
  togglePanel("parked", true);
  expect([calls, store[OPEN]]).toEqual([["open", "close o1", "open"], { id: "o2", tab: "parked" }]);
  togglePanel("needs");
  expect([calls.length, store[OPEN]]).toEqual([3, { id: "o2", tab: "needs" }]);
  togglePanel("needs", true);
  expect(calls).toHaveLength(3);
  togglePanel("needs");
  expect(calls.at(-1)).toBe("close o2");
});

// Cameron 2026-12-26: one place for what needs you, on Home; the sidebar's row goes there and back.
test("the Needs you row goes to Home and back; Parked opens its list there; a layout with no Home keeps the tray", async () => {
  const store: Record<string, any> = {}, calls: string[] = [];
  const stack = (active: string, mod = "astrolabe-asks", part: string | undefined = "home") => ({ id: "root", children: [{ id: "work-main", type: "stack", active, children: [{ id: "main" }, { id: "first-open", type: "block", content: { mod, props: { part } } }] }] });
  let tree: any = stack("main");
  const { homeStack, homeInFront } = await import("../../defaults/mods/astrolabe-asks/homeview.js").catch(async () => {
    const src = (await readFile(here("mods/astrolabe-asks/homeview.js"), "utf8"));
    const body = src.slice(src.indexOf("const isHome ="), src.indexOf("// By name through the background copy")).replace(/^export /gm, "");
    return new Function(`${body}; return { homeStack, homeInFront };`)();
  });
  const { toggleNeeds } = await load("astrolabe-asks", ["toggleNeeds"], {
    shared: (k: string) => store[k], setShared: (k: string, v: unknown) => { store[k] = v; }, settings: () => ({}), layout: () => tree,
    openOverlay: () => { calls.push("tray"); return "o1"; }, closeOverlay: () => {}, run: (c: string) => { if (c !== "astrolabe-asks.refresh") calls.push(c); },
    homeStack, homeInFront, TRAY_W: 1, TRAY_H: 1,
  });
  toggleNeeds();
  tree = stack("first-open");
  toggleNeeds();
  toggleNeeds("needs", true); // a jump never leaves Home
  expect(calls.splice(0)).toEqual(["astrolabe-projects.home", "astrolabe-projects.main", "astrolabe-projects.home"]);
  expect(store["astrolabe.asks.parked"]).toBeUndefined();
  expect(store["astrolabe.asks.top"]).toBeGreaterThan(0); // Home starts at its top, where approvals are
  toggleNeeds("parked");
  expect(calls.splice(0)).toEqual(["astrolabe-projects.home"]);
  expect(store["astrolabe.asks.parked"]).toBeGreaterThan(0);
  tree = { id: "root", children: [] };
  toggleNeeds("parked");
  expect(calls.splice(0)).toEqual(["tray"]);
  // A copy of the layout from before Home moved draws no approval there: it keeps the tray.
  tree = stack("main", "astrolabe-projects");
  store["astrolabe.asks.open"] = null;
  toggleNeeds();
  expect(calls).toEqual(["tray"]);
  // Nor does one whose block names this mod without the part: it draws the sidebar's row.
  tree = stack("first-open", "astrolabe-asks", "row");
  expect(homeStack(tree)).toBeNull();
});

// FORK(text-menu): what each row's menu holds. Return goes somewhere; what ends or clears stands last, with no key.
test("Home's rows have a menu, and a key never answers, ends or clears", async () => {
  const strip = (s: string) => s.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  const [keys, own] = await Promise.all(["shared/rowkeys.js", "mods/astrolabe-asks/tray.js"].map(async (f) => strip(await readFile(here(f), "utf8"))));
  const ran: any[] = [], did: string[] = [];
  const live = [{ pane: "p1", address: "t1", status: "blocked", reason: "error" }, { pane: "p2", address: "t2", status: "blocked", reason: "permission" }];
  const { shortAge, endAsk } = await import("../../defaults/mods/astrolabe-asks/parked.js");
  const env: any = { div: () => null, copyId: () => 1, rowSpot: () => null, RADIUS: {}, agents: () => live, run: (c: string, a: any) => ran.push([c, a]), look: () => null, ...R, shortAge, endAsk };
  const Tray = new Function(...Object.keys(env), `const { LINE, copy, item: entry, open: first, rows: rowKeys } = (() => { ${keys}; return { LINE, copy, item, open, rows }; })(); ${own}; return Tray;`)(...Object.values(env));
  const copied: string[] = [], cx = { notify() {}, focus_handle: () => ({ focus() {} }), timer: { every() {}, after() {} }, write_to_clipboard: (s: string) => copied.push(s) };
  const view: any = { rowsAt: { scroll_to_item: () => {} }, ask: () => did.push("ask"), answeredNow: () => false,
    rowAction: (r: any) => ({ label: "Review", click: r.open ? () => did.push(`go ${r.key}`) : undefined }), reviewAct: () => ({ label: "Review", click: () => did.push("review") }), formAct: () => ({ label: "Fill in", click: () => did.push("form") }) };
  const tray = new Tray(view, cx, true);
  const agent = (key: string, pane: string | null) => ({ key, kind: "agent", reason: pane === "p1" ? "error" : "permission", title: "May I?", at: 0, open: pane && { kind: "pane", pane } });
  const review = (o: any) => ({ key: "r", label: "Plan", title: "The plan", state: "open", blocking: false, clearing: null, review: { kind: "plan", file: "/f" }, ...o });
  const inbox = (o: any) => ({ relay: { forms: [], approvals: [], unreadable: false }, waiting: [], blocking: [], yours: [], reviews: [], later: [], ...o });
  const menu = (o: any) => { const g = tray.items({}, inbox(o)); const i = [...g.hot, ...g.rest, ...g.changed][0]; return i.menu(i).filter((x: any) => x !== false); };
  const said = (items: any[]) => items.map((x) => (x === null ? "-" : `${x.label}${x.key ? ` ${x.key}` : ""}`));
  expect(said(menu({ waiting: [agent("a", "p1")] }))).toEqual(["Go to agent open", "Copy message copy", "-", "Dismiss"]);
  expect(said(menu({ waiting: [agent("a", "p2")] }))).toEqual(["Go to agent open", "Copy question copy"]); // a real question can't be put away
  expect(menu({ waiting: [agent("a", null)] })[0].off).toBe(true);
  menu({ waiting: [agent("a", "p1")] })[3].run(cx);
  expect(ran.splice(0)).toEqual([["agent.dismiss", { terminal: "t1" }]]);
  expect(said(menu({ yours: [{ key: "q", kind: "ask", title: "Which color?", open: { kind: "ask", id: "1" } }] }))).toEqual(["Answer open", "Copy question copy"]);
  const pr = menu({ yours: [{ key: "p", kind: "pr", title: "#2 is clean", open: { kind: "pr", url: "https://github.com/o/r/pull/2" } }] });
  expect(said(pr)).toEqual(["Review open", "Copy title copy", "Copy link long"]);
  pr[2].run(cx); expect(copied.splice(0)).toEqual(["https://github.com/o/r/pull/2"]);
  expect(said(menu({ reviews: [review({})] }))).toEqual(["Review open", "Copy title copy", "-", "Clear"]);
  // A handoff's button answers it, so Return only opens the row.
  menu({ reviews: [review({ review: { kind: "handoff", file: "/f" } })] })[0].run(cx);
  expect(did.splice(0)).toEqual(["ask"]);
});

// FORK(row-picks)
test("several of Home's rows have one menu, and an approval is never picked with others", async () => {
  const strip = (s: string) => s.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  const [keys, own] = await Promise.all(["shared/rowkeys.js", "mods/astrolabe-asks/tray.js"].map(async (f) => strip(await readFile(here(f), "utf8"))));
  const { endAsk, idleShells, SWEEP_FROM, waiting } = await import("../../defaults/mods/astrolabe-asks/parked.js");
  const el: any = new Proxy(() => el, { get: () => el });
  const asking: string[] = [], ran: any[] = [], said: any[] = [], store: any = {}, live = ["t-n1", "t-n2"].map((address) => ({ address, status: "blocked", reason: "error" }));
  const env: any = { div: () => el, copyId: () => 1, rowSpot: () => null, RADIUS: {}, sink: el, agents: () => live, run: (c: string, a: any) => ran.push(a ? [c, a] : [c]), notify: (n: any) => said.push(n),
    spaces: () => [{ id: "s1" }], focused: () => ({ space: "s1" }), endAsk, shared: (k: string) => store[k], layoutOptions: () => ({}), limitMs: () => null, waiting, terminals: () => asking.map((address) => ({ address, status: "blocked" })), home: () => "/h",
    endedRows: () => [], endsIn: () => null, refusal: () => null, idleShells, SWEEP_FROM };
  const Tray = new Function(...Object.keys(env), `const { LINE, copy, item: entry, open: first, rows: rowKeys } = (() => { ${keys}; return { LINE, copy, item, open, rows }; })(); ${own}; return Tray;`)(...Object.values(env));
  let focus = 0;
  const copied: string[] = [], cx: any = { notify() {}, stop_propagation() {}, focus_handle: () => ({ focus: () => focus++, is_focused: () => true }), timer: { every() {}, after() {} }, write_to_clipboard: (s: string) => copied.push(s) };
  const tray = new Tray({ rowsAt: { scroll_to_item() {} }, closePanel() {} }, cx, true);
  const parked = (id: string, o: any = {}) => ({ key: id, kin: "parked", noun: "name", text: id, menu: () => [], parked: { id, title: id, status: "idle", ...o } });
  const need = (key: string, o: any = {}) => ({ key, kin: "needs", noun: "message", text: `${key}?`, menu: () => [], dismiss: `t-${key}`, ...o });
  const S = ["0b9d3f52-1111-4222-8333-444455556666", "1b9d3f52-1111-4222-8333-444455556666"];
  const rows = [need("n1"), need("n2"), need("n3", { noun: "question", dismiss: null }), need("ok", { kin: null }), parked("p1"), parked("p2"), parked("sh", { status: null, shell: true }), ...S.map((id) => parked(id, { ended: 1 }))];
  const draw = () => { tray.list.start(); tray.rows = rows; tray.list.hold(rows.map((r) => r.key)); };
  const pick = (...ids: string[]) => { tray.list.picked.clear(); draw(); for (const id of ids) tray.click(id, () => ran.push(["went", id]))({ modifiers: { platform: true } }, cx); draw(); return tray.list.itemsOf(ids.at(-1)); };
  const words = (items: any[]) => items.map((x) => (x === null ? "-" : x.label));
  let menu = pick("n1", "n2");
  expect([words(menu), focus > 0, ran]).toEqual([["Copy 2 messages", "-", "Dismiss 2"], true, []]);
  menu[0].run(cx); expect(copied).toEqual(["n1?\nn2?"]);
  live[1].reason = "question"; menu[2].run(cx); // one came to a real question meanwhile
  expect([ran.splice(0), said.splice(0)[0].title]).toEqual([[["agent.dismiss", { terminal: "t-n1" }]], "Dismissed 1"]);
  live[1].reason = "error"; pick("n1", "n2")[2].run(cx);
  expect(ran.splice(0)).toEqual([["agent.dismiss", { terminal: "t-n1,t-n2" }]]);
  expect(said.splice(0)).toMatchObject([{ title: "Dismissed 2", verb: "Undo", action: { name: "agent.dismiss", args: { terminal: "t-n1,t-n2", undo: true } } }]);
  expect(words(pick("n1", "n3"))).toEqual(["Copy 2 titles"]); // a real question can't be put away
  pick("n1", "ok"); expect([tray.list.picks(), said.splice(0)[0].title]).toEqual([["n1"], "Approvals are answered one by one"]);
  menu = pick("p1", "p2"); expect(words(menu)).toEqual(["Bring back 2", "Copy 2 names", "-", "End 2"]);
  menu[3].run(cx); expect([ran.splice(0), tray.list.picks()]).toEqual([[["parked-end.endpicked:p1,p2"]], []]);
  pick("p1", "p2")[0].run(cx); expect(ran.splice(0)).toEqual(["p1", "p2"].map((terminal) => ["terminal.keep", { terminal, place: "tab" }]));
  // A shell can't come back, so one question asks first, over the picked ones.
  menu = pick("p1", "sh"); expect(words(menu).at(-1)).toBe("End 2…");
  menu[3].run(cx); expect([ran, tray.asking]).toEqual([[], ["p1", "sh"]]);
  let ask: any;
  tray.ask = (_t: any, _k: string, q: any, _y: string, _n: string, end: any) => { ask = { ...q, end }; };
  tray.endThese({}, [rows[4], rows[6]].map((r: any) => r.parked));
  expect([ask.title, ask.says]).toEqual(["End 2?", "1 of them can't be brought back."]);
  ask.end(); expect(ran.splice(0)).toEqual([["parked-end.endpicked:p1"], ["terminal.kill", { terminal: "sh" }]]);
  asking.push("p1"); ask.end(); expect([ran.splice(0), said.splice(0)[0].title]).toEqual([[["terminal.kill", { terminal: "sh" }]], "Kept 1 waiting for you"]); // it came to a question since
  menu = pick("p1", "p2"); menu[3].run(cx); expect(ran.splice(0)).toEqual([["parked-end.endpicked:p2"]]); asking.length = said.length = 0;
  tray.endThese({}, [{ id: "a", status: "idle", kids: true }, { id: "b", status: "idle" }]);
  expect([ask.title, ask.says]).toEqual(["End 2 and their helpers?", "Helpers end too, and can't be brought back."]);
  // Drawn in another order than the terminals are in, it still asks, once, over the first of them.
  const idle = ["sh", "s2", "s3"], running = ["sh", "p1", "s2", "s3"].map((id) => ({ id, title: id, status: id === "p1" ? "idle" : null, shell: id !== "p1" }));
  store["parked-end.since"] = Object.fromEntries(idle.map((id) => [id, { at: 0 }]));
  Object.assign(tray, { endThese: () => "asks", row: (_t: any, r: any) => r.id, section: () => "line", link: () => el });
  tray.rows = []; tray.asking = ["p1", "sh"]; tray.list.taking = ["p1", "sh"];
  expect(tray.parked({}, running, {})).toEqual(["asks", "p1", "line", "sh", "s2", "s3"]);
  tray.list.taking = ["p1"]; expect([tray.parked({}, running, {}).includes("asks"), tray.asking]).toEqual([false, null]); // other picks: another question
  // One that waits for an answer is never ended with others.
  asking.push("w"); tray.rows = []; tray.parked({}, [{ id: "w", title: "w", status: "blocked" }], {}); expect(tray.rows[0].kin).toBeNull();
  expect([...waiting([{ address: "p" }, { address: "h", parent: "p" }, { address: "g", parent: "h", status: "blocked" }, { address: "o" }])]).toEqual(["g", "h", "p"]); // with a helper under it
  menu = pick(...S); expect(words(menu)).toEqual(["Bring back 2", "Copy 2 names", "-", "Forget 2"]);
  menu[3].run(cx); expect(ran.splice(0)).toEqual([[`parked-end.forget:${S.join(",")}`]]);
  expect(words(pick("p1", S[0]))).toEqual(["Bring back 2", "Copy 2 names"]);
  // Escape lets go first, and a plain click does what it did.
  tray.key({ key: "escape" }, cx); expect(tray.list.picks()).toEqual([]);
  pick("p1", "p2"); tray.click("p1", () => ran.push(["went"]))({}, cx); expect([tray.list.picks(), ran]).toEqual([[], [["went"]]]);
});

// End, then End it, without moving the mouse.
test("the yes of a Parked question stands where the button that asked was, and a double click is no answer", async () => {
  const strip = (s: string) => s.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  const [keys, own] = await Promise.all(["shared/rowkeys.js", "mods/astrolabe-asks/tray.js"].map(async (f) => strip(await readFile(here(f), "utf8"))));
  const parkedJs = await import("../../defaults/mods/astrolabe-asks/parked.js");
  // An element that keeps its children and what was set on it.
  const make = (): any => {
    const node: any = { kids: [], set: {} };
    const el: any = new Proxy(node, { get: (_n, k: string) => (k === "kids" || k === "set" ? node[k] : k === "child" ? (c: any) => (node.kids.push(c), el) : k === "children" ? (c: any[]) => (node.kids.push(...c), el)
      : k === "when" ? (on: any, f: any) => (on ? f(el) : el) : (...a: any[]) => { node.set[k] = a.length > 1 ? a : a[0] ?? true; return el; }) });
    return el;
  };
  const ran: any[] = [], store: any = {}, live: any[] = [];
  const env: any = { div: make, h_flex: make, v_flex: make, svg: make, TEXT: {}, RADIUS: {}, tall: (h: number) => h, lift: () => null, liftText: () => null, sink: null, dim: null, brighten: () => null, dimMore: null, statusMark: make, look: () => null,
    copyId: () => 1, rowSpot: () => null, agents: () => [], panes: () => [], spaces: () => [{ id: "s1" }], focused: () => ({ space: "s1" }), terminals: () => live, home: () => "/h", layoutOptions: () => ({}), notify() {},
    run: (...a: any[]) => ran.push(a), shared: (k: string) => store[k], setShared: (k: string, v: any) => { store[k] = v; }, ...parkedJs };
  const Tray = new Function(...Object.keys(env), `const { LINE, copy, item: entry, open: first, rows: rowKeys } = (() => { ${keys}; return { LINE, copy, item, open, rows }; })(); ${own}; return Tray;`)(...Object.values(env));
  const cx: any = { notify() {}, stop_propagation() {}, focus_handle: () => ({ focus() {}, is_focused: () => true }), timer: { every() {}, after() {} } };
  const tray = new Tray({ rowsAt: { scroll_to_item() {} }, closePanel() {} }, cx, true);
  const shell = { id: "sh", title: "bash", sub: "shell", status: null, shell: true, kids: false }, agent = { id: "ag", title: "docs", sub: "Claude", status: "idle", shell: false, kids: false };
  // The group of buttons at the end of what a row or a question drew.
  const group = (el: any): any => (el.kids?.some((k: any) => /^pk-/.test(k?.set?.id)) ? el : (el.kids ?? []).map(group).find(Boolean));
  const buttons = (el: any) => group(el).kids.filter((k: any) => k.set.id).map((b: any) => ({ id: b.set.id, says: b.kids[0], click: (n?: number) => b.set.on_click(n === undefined ? {} : { click_count: n }, cx) }));
  const words = (el: any) => buttons(el).map((b: any) => b.says);

  tray.over = "sh";
  const row = tray.row({}, shell, "");
  expect(words(row)).toEqual(["Bring back", "End"]);
  buttons(row)[1].click(1);
  expect([tray.asking, ran]).toEqual(["sh", []]);
  const asks = tray.confirm({}, shell, null);
  expect(words(asks)).toEqual(["Keep it", "End it"]);
  // From the row's top, so more lines of words don't move them down.
  expect([group(asks).set.self_start, group(asks).set.min_h, group(asks).kids[0].kids.length]).toEqual([true, 38, 2]);
  // The second click of a double on End, and a third, leave the question open.
  buttons(asks)[1].click(2); buttons(asks)[1].click(3);
  expect([tray.asking, ran]).toEqual(["sh", []]);
  buttons(asks)[1].click(1);
  expect([tray.asking, ran.splice(0)]).toEqual([null, [["terminal.kill", { terminal: "sh" }]]]);
  // A click from a key counts none.
  tray.asking = "sh"; buttons(tray.confirm({}, shell, null))[1].click();
  expect(ran.splice(0)).toEqual([["terminal.kill", { terminal: "sh" }]]);
  // Keep it stands over Bring back, which a double click on it doesn't press.
  tray.asking = "sh"; buttons(tray.confirm({}, shell, null))[0].click(1);
  const again = tray.row({}, shell, "");
  buttons(again)[0].click(2); again.set.on_click({ click_count: 2 }, cx);
  expect([tray.asking, ran]).toEqual([null, []]);
  // Nor does one on End it press the next row's End or Forget.
  const ended = { id: "s-1", title: "theme", sub: "", ended: 1 };
  tray.over = "ag"; buttons(tray.row({}, agent, ""))[1].click(2);
  tray.over = "s-1"; buttons(tray.row({}, ended, ""))[1].click(2);
  expect([tray.asking, ran]).toEqual([null, []]);
  tray.over = "sh";
  buttons(again)[0].click(1);
  expect(ran.splice(0)).toEqual([["terminal.keep", { terminal: "sh", place: "tab" }]]);

  // An agent that can't come back is asked about when its session has been read, maybe under a second press on End.
  live.push({ address: "ag", state: "live", foreground: { pid: 1 }, labels: { transcript_path: "/t" } });
  const cant = (ago: number) => { store["parked-end.cant"] = { terminal: "ag", why: "its session was never saved", at: Date.now() - ago, agent: 1, path: "/t" }; return tray.confirm({}, agent, "its session was never saved"); };
  buttons(cant(100))[1].click(1);
  expect([ran, Boolean(store["parked-end.cant"])]).toEqual([[], true]);
  buttons(cant(5000))[1].click(1);
  expect([ran.splice(0), store["parked-end.cant"]]).toEqual([[["terminal.kill", { terminal: "ag" }]], null]);

  // The question over picked rows, and the one for all idle shells.
  expect(words(tray.endThese({}, [shell, agent]))).toEqual(["Keep them", "End them"]);
  const idle = ["a", "b", "c"].map((id) => ({ ...shell, id }));
  store["parked-end.since"] = Object.fromEntries(idle.map((r) => [r.id, { at: 0 }]));
  tray.asking = "*"; tray.rows = [];
  expect(words(tray.parked({}, idle, {})[0])).toEqual(["Keep them", "End them"]);
});

test("a row that came back while you were away goes to its agent from its menu", async () => {
  const strip = (s: string) => s.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  const [keys, own] = await Promise.all(["shared/rowkeys.js", "mods/astrolabe-asks/tray.js"].map(async (f) => strip(await readFile(here(f), "utf8"))));
  const el: any = new Proxy(() => el, { get: () => el });
  const ran: any[] = [];
  const env: any = { div: () => el, h_flex: () => el, TEXT: {}, RADIUS: {}, tall: (height: number) => height, rowSpot: () => null, statusMark: () => el, lift: () => el, sink: el,
    copyId: () => 1, look: () => null, shared: () => null, setShared() {}, agents: () => [{ pane: "p1" }], run: (c: string, a: any) => ran.push([c, a]), ...R };
  const { shortAge } = await import("../../defaults/mods/astrolabe-asks/parked.js");
  env.shortAge = shortAge;
  const Tray = new Function(...Object.keys(env), `const { LINE, copy, item: entry, open: first, rows: rowKeys } = (() => { ${keys}; return { LINE, copy, item, open, rows }; })(); ${own}; return Tray;`)(...Object.values(env));
  const tray = Object.assign(Object.create(Tray.prototype), { rows: [], list: { at: null, picked: new Set(), click: (_id: string, go: any) => go }, onHome: true, view: { closePanel() {} }, items: () => ({ hot: [], rest: [], later: [], changed: [] }), section: () => el, link: () => el, menued: () => el });
  const line = { address: "t1", pane: "p1", name: "auth-fix", status: "done", text: "Finished.", at: 1 };
  tray.needs({}, { data: null, relay: { approvals: [], read: true }, recap: { leftAt: 0, backAt: 1, spend: null, lines: [line] } });
  const items = tray.rows[0].menu();
  expect(items.map((i: any) => i.label)).toEqual(["Go to agent", "Copy name"]);
  items[0].run({});
  expect(ran).toEqual([["pane.focus", { pane: "p1" }]]);
});

test("an agent's question is a whole title over its own card, says who asked, and opens its chat once", () => {
  const question = "Where should the notes live? ".repeat(20).trim();
  const asked = (id: string, ...questions: string[]) => ({ id, sessionId: "cc-1", title: question.slice(0, 100), inputKind: "question", questions: questions.map((q) => ({ question: q, options: [] })) });
  const { forms } = R.relayAsks({ forms: [asked("apr_1", question), asked("apr_2", "One?", "Two?"), { ...asked("apr_3"), title: "No choices came" }, { ...asked("apr_4", "x"), inputKind: "text", title: "Name it" }] });
  expect(forms).toEqual([
    { id: "apr_1", session: "cc-1", title: question, asks: 1 },
    { id: "apr_2", session: "cc-1", title: "2 questions for you", asks: 2 },
    { id: "apr_3", session: "cc-1", title: "No choices came" },
    { id: "apr_4", session: "cc-1", title: "Name it" },
  ]);
  const sessions = [{ id: "cc-1", harness: "claude-code", topic: "Retry\u202e fix" }];
  expect(R.askedBy("cc-1", sessions, [])).toEqual({ who: "Retry fix · Claude Code", open: { command: "tab.new", args: { mod: "astrolabe-session", props: { session: "cc-1" } } } });
  expect(R.askedBy("cc-1", sessions, [{ pane: "p9", mod: "astrolabe-session", session: "cc-1" }]).open).toEqual({ command: "pane.focus", args: { pane: "p9" } });
  expect(R.askedBy(null, null, [{ pane: "p9", mod: "astrolabe-session" }])).toEqual({ who: "An agent", open: null });
});

// The list moves for an approval, so an answer being typed gives up the keys: Enter must not send what is out of sight.
test("Home goes to its top for a new approval or when asked for, and takes the keys from an answer being typed", async () => {
  const store: Record<string, any> = {}, went: number[] = [];
  let focused = 0;
  const source = (await readFile(here("mods/astrolabe-asks/tray.js"), "utf8")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  const none = () => [];
  const env = { shared: (k: string) => store[k], parkedRows: none, endedRows: none, terminals: none, panes: none, home: () => "/h", layout: none, homeInFront: () => true };
  const Tray = new Function(...Object.keys(env), `${source}; return Tray;`)(...Object.values(env));
  const view: any = { asking: null, rowsAt: { scroll_to_item: (n: number) => went.push(n) } };
  const list = { at: null, start: () => {}, hold: () => {} };
  const tray = Object.assign(Object.create(Tray.prototype), { list, view, onHome: true, approved: null, first: null, handle: { focus: () => { focused++; } },
    needs: () => ["row"], parked: () => ["p1", "p2"], section: () => "line", link: () => "link" });
  const draw = (...ids: string[]) => { tray.home({}, { relay: { approvals: ids.map((id) => ({ id })), forms: [{ id: "frm_1" }] } }); return went.splice(0); };
  expect(draw()).toEqual([]); // a form that opens the relay's page moves nothing
  expect(draw("a")).toEqual([0]);
  expect(draw("a")).toEqual([]);
  // Typing: the new one shows, the box gives up the keys, and what it holds can't be sent unseen.
  view.asking = { key: "q", typing: true };
  tray.first = { key: "q" };
  expect(draw("a", "b")).toEqual([0]);
  expect([view.asking.moved, tray.wantsKeys]).toEqual([true, true]);
  tray.at = "old row";
  tray.read({});
  expect(tray.at).toBeNull(); // so an Enter on its way opens nothing
  expect([focused, tray.wantsKeys]).toEqual([1, false]);
  // The window was not in front, so the box had let go: nothing takes the keys, and Enter still won't send.
  view.asking = { key: "q", typing: false };
  expect(draw("a", "b", "b2")).toEqual([0]);
  expect([view.asking.moved, Boolean(tray.wantsKeys)]).toEqual([true, false]);
  // Asked for while typing: to the top, and the list takes the keys from the box on its next look.
  store["astrolabe.asks.top"] = 1;
  expect(draw("a", "b")).toEqual([0]);
  expect(tray.wantsKeys).toBe(true);
  tray.read({});
  expect([focused, tray.wantsKeys]).toEqual([2, false]);
  // Parked: its rows come into view, unless an approval is new: that one shows first.
  view.asking = null;
  store["astrolabe.asks.parked"] = 1;
  expect(draw("a", "b")).toEqual([5]);
  store["astrolabe.asks.parked"] = 2;
  expect(draw("a", "b", "c")).toEqual([0]);
  expect(draw("a", "b", "c")).toEqual([]);
});

test("Enter in an answer box the list moved away brings it back and says so, and never sends", async () => {
  const { Asks } = await load("astrolabe-asks", ["Asks"], { InputState: { new: () => { const on: any = {}; return { on: (e: string, f: any) => { on[e] = f; }, value: () => "main", fire: (e: string) => on[e]({}, { notify() {} }) }; } } });
  const went: number[] = [], sent: string[] = [];
  const v = Object.assign(Object.create(Asks.prototype), { asking: null, rowsAt: { scroll_to_item: (n: number) => went.push(n) }, tray: { rows: [{ key: "q", i: 4 }] }, sendTyped: (r: any) => sent.push(r.key) });
  v.ask({ key: "q", open: { id: "x" } }, { notify() {}, spawn() {} });
  const box = v.asking.box;
  box.fire("submit");
  expect([went, sent.splice(0)]).toEqual([[], ["q"]] as any);
  v.asking.moved = true;
  box.fire("submit");
  box.fire("submit");
  expect([went, sent]).toEqual([[4, 4], []] as any);
  expect(v.asking.said).toContain("Press Send");
  v.asking.moved = false;
  v.tray.wantsKeys = true;
  box.fire("submit");
  expect(sent).toEqual([]);
});
