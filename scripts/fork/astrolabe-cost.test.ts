// FORK(astrolabe-cost): the cost feed's rules (defaults/mods/astrolabe-cost/cost.js, CAM-2386), the
// Cost pane's session rows and warnings, and the copies of cost.js in astrolabe-tabs, sheet-pane and astrolabe-asks.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import * as cost from "../../defaults/shared/cost.js";
import * as Draw from "../../defaults/shared/draw.js";
import * as history from "../../defaults/mods/astrolabe-cost/history.js";
import * as W from "../../defaults/mods/astrolabe-cost/window.js";

const read = (p: string) => readFile(new URL(`../../defaults/mods/${p}`, import.meta.url), "utf8");
const readShared = (p: string) => readFile(new URL(`../../defaults/shared/${p}`, import.meta.url), "utf8");
const term = (address: string, labels: Record<string, unknown> = {}, extra: Record<string, unknown> = {}) => ({ address, labels, parent: null, ...extra });
const NOON = new Date(2026, 11, 7, 12, 0, 0).getTime();
const sec = (ms: number) => String(Math.floor(ms / 1000));

test("shared cost.js is imported by astrolabe-cost, astrolabe-tabs, sheet-pane and astrolabe-asks with no local copies", async () => {
  expect((await readShared("cost.js")).length).toBeGreaterThan(0);
  for (const [m, f] of [["astrolabe-cost", "main.js"], ["astrolabe-tabs", "main.js"], ["sheet-pane", "context.js"], ["astrolabe-asks", "main.js"]] as const) {
    expect(await read(`${m}/cost.js`).catch(() => null)).toBeNull();
    expect(await read(`${m}/${f}`)).toContain('from "astrolabe/cost.js"');
  }
});

test("labels count only as plain numbers in range; anything else is not reported", () => {
  expect(cost.contextOf(term("t1", { context_pct: "42" }))).toBe(42);
  expect(cost.contextOf(term("t1", { context_pct: "86.5" }))).toBe(86.5);
  for (const bad of ["", "abc", "-1", "101", "1e2", "42%", " ", "0x10"]) expect(cost.contextOf(term("t1", { context_pct: bad }))).toBeNull();
  expect(cost.contextOf(term("t1"))).toBeNull();
  expect(cost.contextOf(undefined)).toBeNull();
  expect(cost.spendOf(term("t1", { cost_usd: "3.10" }))).toBe(3.1);
  for (const bad of ["-3", "$3", "3,10", "Infinity", "NaN", "12345678"]) expect(cost.spendOf(term("t1", { cost_usd: bad }))).toBeNull();
});

test("a rate-limit window counts only while it has not reset, and at most 8 days out", () => {
  const live = term("t1", { limit_pct: "72", limit_reset: sec(NOON + 3600_000) });
  expect(cost.limitOf(live, NOON)).toEqual({ pct: 72, reset: Math.floor((NOON + 3600_000) / 1000) * 1000 });
  expect(cost.limitOf(term("t1", { limit_pct: "72", limit_reset: sec(NOON - 1000) }), NOON)).toBeNull();
  expect(cost.limitOf(term("t1", { limit_pct: "72", limit_reset: sec(NOON + 9 * 86400_000) }), NOON)).toBeNull();
  expect(cost.limitOf(term("t1", { limit_pct: "72" }), NOON)).toBeNull();
  // The fullest window wins: rate limits are per account.
  const other = term("t2", { limit_pct: "75", limit_reset: sec(NOON + 3600_000) });
  expect(cost.pace([live, other, term("t3")], NOON)?.terminal.address).toBe("t2");
  expect(cost.pace([term("t3")], NOON)).toBeNull();
});

test("the run-out time projects the pace inside the five-hour window, else null", () => {
  // Window started 2.5 h ago, 50% used: at this pace it runs out exactly at the reset, so no warning time.
  expect(cost.runsOutAt({ pct: 50, reset: NOON + 2.5 * 3600_000 }, NOON)).toBeNull();
  // 80% used after 2.5 h: the rest goes in 37.5 minutes.
  expect(cost.runsOutAt({ pct: 80, reset: NOON + 2.5 * 3600_000 }, NOON)).toBe(NOON + 37.5 * 60_000);
  expect(cost.runsOutAt({ pct: 0, reset: NOON + 3600_000 }, NOON)).toBeNull();
});

test("the ledger counts today's spend across resets, missing terminals and the day change", () => {
  let l = cost.advance(null, [term("t1", { cost_usd: "2" }), term("t2")], NOON);
  expect(cost.spentToday(l)).toBe(2);
  expect(cost.sessionToday(l, "t2")).toBeNull();
  l = cost.advance(l, [term("t1", { cost_usd: "5" })], NOON + 60_000);
  expect(cost.spentToday(l)).toBe(5);
  // /clear starts the session's spend again from zero: what it spent stays counted.
  l = cost.advance(l, [term("t1", { cost_usd: "1" })], NOON + 120_000);
  expect(cost.spentToday(l)).toBe(6);
  expect(cost.sessionToday(l, "t1")).toBe(1);
  // The app restarting shows no terminals for a moment: nothing is lost or counted twice.
  l = cost.advance(l, [], NOON + 180_000);
  l = cost.advance(l, [term("t1", { cost_usd: "1.5" })], NOON + 240_000);
  expect(cost.spentToday(l)).toBe(6.5);
  // Midnight: today starts at zero from each session's last value; yesterday is kept.
  const tomorrow = new Date(2026, 11, 8, 0, 5).getTime();
  l = cost.advance(l, [term("t1", { cost_usd: "2" })], tomorrow);
  expect(l.day).toBe("2026-12-08");
  expect(l.yesterday).toBe(6.5);
  expect(cost.spentToday(l)).toBe(0.5);
});

test("the ledger takes no shape it did not write, and stays bounded", () => {
  for (const junk of [{ v: 2 }, "x", 7, [], { v: 1, day: 3 }]) {
    const l = cost.advance(junk, [term("t1", { cost_usd: "1" })], NOON);
    expect(cost.spentToday(l)).toBe(1);
  }
  expect(cost.spentToday({ v: 1, day: "2026-12-07", closed: -5, seen: { t1: { base: "x", last: 3 } } })).toBe(3);
  const many = Array.from({ length: cost.LEDGER_MAX + 10 }, (_, i) => term(`t${i}`, { cost_usd: "1" }));
  const l = cost.advance(null, many, NOON);
  expect(Object.keys(l.seen).length).toBe(cost.LEDGER_MAX);
  expect(cost.spentToday(l)).toBe(cost.LEDGER_MAX + 10);
});

test("a ledger keeps no inherited or odd keys, no out-of-range sums, and compares by content", () => {
  // __proto__ and constructor are plain own entries in a prototype-free map; "bad key!" is dropped.
  const odd = JSON.parse('{"v":1,"day":"2026-12-07","closed":1e308,"yesterday":-4,"seen":{"__proto__":{"base":0,"last":5},"constructor":{"base":0,"last":2},"t1":{"base":0,"last":3},"bad key!":{"base":0,"last":9}}}');
  expect(cost.spentToday(odd)).toBe(10);
  expect(cost.spentYesterday(odd)).toBe(0);
  expect(cost.sessionToday(odd, "toString")).toBeNull();
  expect(cost.sessionToday(odd, "constructor")).toBe(2);
  expect(Object.getPrototypeOf(cost.advance(null, [], NOON).seen)).toBeNull();
  expect(JSON.parse(JSON.stringify(cost.advance(odd, [], NOON))).seen.constructor).toEqual({ base: 0, last: 2 });
  const l = cost.advance(null, [term("t1", { cost_usd: "1" }), term("t2", { cost_usd: "1" })], NOON);
  // The host may hand shared state back with its keys in another order: still the same ledger.
  const reordered = { yesterday: null, v: 1, seen: { t2: { last: 1, base: 0 }, t1: { last: 1, base: 0 } }, day: l.day, closed: 0 };
  expect(cost.sameLedger(l, reordered)).toBe(true);
  expect(cost.sameLedger(l, cost.advance(l, [term("t1", { cost_usd: "2" })], NOON))).toBe(false);
  expect(cost.sameLedger(null, null)).toBe(true);
  expect(cost.sameLedger(l, null)).toBe(false);
  // A ledger from another day (no background copy moving it on) reads as nothing reported.
  expect(cost.spentToday(l, NOON)).toBe(2);
  expect(cost.spentToday(l, NOON + 86400_000)).toBeNull();
  expect(cost.sessionToday(l, "t1", NOON + 86400_000)).toBeNull();
  expect(cost.spentYesterday({ ...l, yesterday: 4 }, NOON + 86400_000)).toBeNull();
  // The total stays under $10M however many sessions a crafted ledger holds.
  const big = { v: 1, day: l.day, closed: 9e6, seen: { t1: { base: 0, last: 9e6 }, t2: { base: 0, last: 9e6 } } };
  expect(cost.spentToday(big)).toBe(9999999.99);
});

test("what nobody reports reads as a dash, never a zero", () => {
  expect(cost.chipText(null, null)).toBe("– · –");
  expect(cost.chipText({ pct: 72.2 }, 12.4)).toBe("72% · $12");
  expect(cost.chipText({ pct: 5 }, 4.2)).toBe("5% · $4.20");
  expect(cost.money(0)).toBe("$0.00");
  expect(cost.spentToday(cost.advance(null, [term("t1")], NOON))).toBeNull();
});

test("a pane header shows context only past 80%", () => {
  expect(cost.contextChip(term("t1", { context_pct: "80" }))).toBeNull();
  expect(cost.contextChip(term("t1", { context_pct: "86" }))).toBe("Context 86%");
  expect(cost.contextChip(term("t1"))).toBeNull();
  expect(cost.paceStep(79)).toBe(0);
  expect(cost.paceStep(80)).toBe(1);
  expect(cost.paceStep(95)).toBe(2);
  expect(cost.dailyLine("40")).toBe(40);
  for (const bad of ["", "0", "-4", "abc", null]) expect(cost.dailyLine(bad)).toBeNull();
});

// main.js with its imports dropped and cost.js's names handed in.
async function loadMain(names: string[]) {
  const source = (await read("astrolabe-cost/main.js")).replace(/^import [^;]*;\n/gm, "").replace(/export default class Cost extends View[\s\S]*$/, "").replace(/^export /gm, "");
  const env = { ...cost } as Record<string, unknown>;
  return new Function(...Object.keys(env), `${source}; return { ${names.join(", ")} };`)(...Object.values(env));
}

test("the Cost pane lists one row per session, its helpers counted, helpers never their own row", async () => {
  const { sessions } = await loadMain(["sessions"]);
  const terminals = [
    term("t1", { context_pct: "42", cost_usd: "3.10" }, { name: "login-fix" }),
    term("t2", { context_pct: "86" }),
    term("t5", {}, { parent: "t2" }),
    term("t6", {}, { parent: "t2" }),
  ];
  const agents = [
    { address: "t1", pane: "p1", program: { name: "Claude Code" } },
    { address: "t2", pane: "p2", pane_name: "queue-work", program: { name: "Pi" } },
    { address: "t5", pane: null, program: { name: "Claude Code" } },
  ];
  const ledger = cost.advance(null, terminals, NOON);
  const rows = sessions(agents, terminals, ledger, NOON);
  expect(rows.map((r: any) => [r.name, r.harness, r.context, r.spend, r.helpers])).toEqual([
    ["login-fix", "Claude Code", 42, 3.1, 0],
    ["queue-work", "Pi", 86, null, 2],
  ]);
});

test("limits warn once per window and step, and the daily line once per day", async () => {
  const { warnings } = await loadMain(["warnings"]);
  const sent = new Set<string>();
  const limit = { pct: 82, reset: NOON + 3600_000 };
  const first = warnings(limit, 41, 40, "2026-12-07", sent, NOON);
  expect(first.map((w: any) => w.title)).toEqual(["Rate limit at 82%", "Spend today passed $40.00"]);
  for (const w of first) {
    expect(w.body).toContain("Agents keep running.");
    sent.add(w.key);
  }
  expect(warnings(limit, 45, 40, "2026-12-07", sent, NOON + 5000)).toEqual([]);
  // A label that moves the reset time each tick earns no new toast.
  expect(warnings({ ...limit, reset: limit.reset + 7000 }, 45, 40, "2026-12-07", sent, NOON + 10000)).toEqual([]);
  expect(warnings({ ...limit, pct: 96 }, 45, 40, "2026-12-07", sent, NOON + 15000).map((w: any) => w.title)).toEqual(["Rate limit at 96%"]);
  expect(warnings({ pct: 50, reset: limit.reset }, null, null, "2026-12-07", new Set(), NOON)).toEqual([]);
});

// An allowlist, as the tab row's: the background copy runs on every layout, so a new power in it
// (another command, a shared key, the relay state, an approval) turns this red.
test("astrolabe-cost uses only its allowed imports, commands and shared keys", async () => {
  const code = (await read("astrolabe-cost/main.js")).replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  const imports = code.match(/^\s*import\b[^;]*;/gm) ?? [];
  expect(imports.map((i) => i.match(/"([^"]+)";$/)?.[1])).toEqual(["gpui-kit", "gpui-base", "herdr", "astrolabe/cost.js", "astrolabe/actions.js", "./costlook.js", "./history.js", "astrolabe/parts.js", "astrolabe/toolbar.js", "astrolabe/tokens.js"]);
  expect(`${code.match(/\bimport\s*\*|\bimport\s*\(|^\s*export\b[^;\n]*\bfrom\b/m)?.[0] ?? "none"}`).toBe("none");
  const herdr = [...code.matchAll(/import\s*\{([^}]*)\}\s*from\s*"herdr"/g)].flatMap((m) => m[1].split(",").map((n) => n.trim()).filter(Boolean));
  expect(herdr).toEqual(["agents", "checking", "focused", "nextCommand", "notify", "panes", "props", "run", "setShared", "settings", "shared", "spendHistory", "spendScan", "terminals", "theme"]);
  // What it draws with reaches nothing: values and callbacks are handed in.
  for (const f of ["costlook.js", "history.js", "window.js"]) expect(`${f}: ${(await read(`astrolabe-cost/${f}`)).match(/from "herdr[^"]*"|\bimport\s*\(|(?<!\.)\b(run|setShared|exec)\s*\(/)?.[0] ?? "none"}`).toBe(`${f}: none`);
  for (const f of ["draw.js", "parts.js"]) expect(`${f}: ${(await readShared(f)).match(/from "herdr[^"]*"|\bimport\s*\(|(?<!\.)\b(run|setShared|exec)\s*\(/)?.[0] ?? "none"}`).toBe(`${f}: none`);
  const body = code.replace(/^\s*import\b[^;]*;/gm, "");
  expect(`${body.match(/(^|[=:(,])\s*(run|setShared|notify)\b(?!\s*\()/m)?.[0] ?? "none"}`).toBe("none");
  const COMMANDS = ["pane.focus", "pane.split", "pane.rename", "astrolabe-cost.open"];
  const READ_KEYS = ["space.colors"]; // shared, read only: a project's hue
  for (const [, , c] of code.matchAll(/(["'`])([a-z][a-z-]*\.[a-z_]+)\1/g)) expect(`${c}`).toBe([...COMMANDS, ...READ_KEYS].includes(c) ? c : "<not allowed>");
  for (const [, arg] of code.matchAll(/\brun\s*\(\s*([^,)]+)/g)) expect(arg.trim()).toMatch(/^"(pane\.focus|pane\.split|pane\.rename)"$/);
  for (const [, key] of code.matchAll(/\bsetShared\s*\(\s*([^,)]+)[,)]/g)) expect(["LEDGER_KEY", "LINE_KEY", "HISTORY_KEY"]).toContain(key.trim());
  for (const word of ["astrolabe.state", "herdr-native", "approval", "openOverlay", "exec", "writeTextFile"]) expect(`${word}: ${code.includes(word)}`).toBe(`${word}: false`);
  // A toast's click only opens the Cost pane.
  for (const [, action] of code.matchAll(/\baction\s*:\s*([^,\n}]*\}?)/g)) expect(action).toBe('{ name: "astrolabe-cost.open" }');
  expect(code.match(/\baction\s*:/g)?.length).toBe(1);
  expect(cost.LEDGER_KEY).toBe("astrolabe.cost.ledger");
  expect(cost.LINE_KEY).toBe("astrolabe.cost.dailyLine");
  expect(history.HISTORY_KEY).toBe("astrolabe.cost.history");
  expect((await read("astrolabe-cost/history.js")).match(/^import .*$/gm)).toEqual(['import { DASH, money } from "astrolabe/cost.js";']);
});

// FORK(spend): the history under the live figures (#443).
const sum = (over: Record<string, unknown> = {}) => ({ turns: 3, input: 1200, output: 950, cacheRead: 4_500_000, cacheWrite: 120_000, cost: 1.25, estimated: false, unpriced: 0, ...over });

test("a history row keeps cache reads apart from new input and marks estimates", () => {
  expect(history.historyRow(sum())).toEqual({ turns: "3", input: "1.2K", output: "950", cacheRead: "4.5M", cacheWrite: "120K", cost: "$1.25" });
  expect(history.spent(sum({ estimated: true }))).toBe("~$1.25");
  expect(history.spent(sum({ estimated: true, unpriced: 2 }))).toBe("~$1.25+");
  expect(history.spent(sum({ cost: null, unpriced: 3 }))).toBe("–"); // unknown, never zero
  expect(history.spent(sum({ cost: 0 }))).toBe("$0.00");
  expect(history.spent(sum({ cost: 0.001, estimated: true }))).toBe("~<$0.01");
  expect([999, 1000, 99_950, 999_499, 999_500, 2_000_000_000, null].map((n) => history.count(n as number))).toEqual(["999", "1K", "100K", "999K", "1M", "2B", "–"]);
});

test("the history's note says what is estimated, left out and covered", () => {
  const note = (total: object, more = 0) => history.historyNote({ total, more, prices: "2026-12-24" });
  expect(note(sum())).toMatch(/^Tokens: New in .* Claude Code and Pi on this computer; a Pi or subagent turn has a branch only if .*\.$/);
  expect(note(sum())).not.toContain("~");
  expect(note(sum({ estimated: true }))).toContain("table of 2026-12-24");
  expect(note(sum({ unpriced: 1 }))).toContain("leaves out 1 turn (subagents' included)");
  expect(note(sum(), 4)).toContain("4 more not listed");
  expect(history.missingNote({ skipped: 12, unreadable: 1 })).toMatch(/^12 older transcripts are not read.* 1 transcript can't be read/);
  for (const whole of [null, {}, { skipped: 0, unreadable: 0 }]) expect(history.missingNote(whole)).toBeNull();
  expect(history.readingNote({ reading: 0 })).toContain("0% done. Sums are partial");
  for (const done of [null, {}, { reading: null }]) expect(history.readingNote(done)).toBeNull();
});

test("only this computer's transcript labels are scanned", () => {
  const path = "/c/projects/-w/a.jsonl";
  expect(history.transcripts([term("t1", { transcript_path: ` ${path} ` }), term("t2", { transcript_path: path }), term("vps/t3", { transcript_path: "/other/projects/x/b.jsonl" }), term("t4"), null as any])).toEqual([path]);
  expect(history.transcripts(undefined)).toEqual([]);
});

// The Cost class with its views stubbed: what a background copy and a pane do with the ledger.
async function costClass(env: Record<string, unknown>) {
  const source = (await read("astrolabe-cost/main.js")).replace(/^import [^;]*;\n/gm, "").replace("export default class", "class").replace(/^export /gm, "");
  const all = { View: class {}, ...cost, ...history, ...env };
  return new Function(...Object.keys(all), `${source}; return Cost;`)(...Object.values(all));
}

test("the background copy scans on, tells the pane only of new turns, and survives a failed scan", async () => {
  const answers: any[] = [{ added: 0, behind: true }, { added: 9, behind: true }, new Error("disk full"), { added: 0, behind: false }, { added: 0, behind: false }, { added: 2, behind: false }];
  const waits: number[] = [], told: string[] = [];
  const Cost = await costClass({
    terminals: () => [], console: { log() {} },
    setShared: (key: string) => told.push(key),
    spendScan: async () => { const a = answers.shift(); if (a instanceof Error) throw a; return a; },
  });
  const stop = new Error("stop");
  const cx = { sleep: async (ms: number) => { waits.push(ms); if (!answers.length) throw stop; } };
  await expect(new Cost().scan(cx)).rejects.toBe(stop);
  expect(waits).toEqual([history.SCAN_START_MS, history.SCAN_SOON_MS, history.SCAN_SOON_MS, history.SCAN_MS, history.SCAN_MS, history.SCAN_MS, history.SCAN_MS]);
  // The backlog's start (its next step came within PROGRESS_MS), its end, and the two new turns.
  expect(told).toEqual(Array(3).fill("astrolabe.cost.history"));
});

test("the pane asks once per range, grouping and new turn, and a late answer never replaces a newer one", async () => {
  const asked: any[] = [];
  let rev = 1;
  const Cost = await costClass({ shared: () => rev, spendHistory: (q: any) => new Promise((done, fail) => asked.push({ q, done, fail })) });
  const pane = Object.assign(new Cost(), { range: "7d", by: "project", asks: 0, asked: null, history: null, shown: null });
  const running: Promise<void>[] = [];
  const cx: any = { notify() {}, spawn: (f: any) => running.push(f(cx)) };
  pane.load(cx);
  pane.load(cx);
  expect(asked.map((a) => a.q)).toEqual([{ range: "7d", by: "project" }]);
  pane.by = "day";
  pane.load(cx);
  asked[1].done("days");
  asked[0].done("projects");
  await Promise.all(running);
  expect(pane.history).toBe("days");
  expect(pane.shown).toEqual({ range: "7d", by: "day" }); // the table's heading follows its sums
  rev = 2;
  pane.load(cx);
  expect(asked.length).toBe(3);
  // A failed ask keeps sums for the same choice, and drops them for another.
  asked[2].fail(new Error("no"));
  await Promise.all(running);
  expect([pane.history, pane.historyError]).toEqual(["days", "no"]);
  pane.by = "pr";
  pane.load(cx);
  asked[3].fail(new Error("no"));
  await Promise.all(running);
  expect(pane.history).toBeNull();
});

// ---- the Usage pane (costlook.js), under a theme that names the look ----

const at = (h: number, m = 0) => new Date(2026, 11, 7, h, m).getTime();
test("the window: how much has gone, and its hours where they fall", () => {
  const limit = (reset: number, pct = 38) => ({ pct, reset });
  expect(W.windowOf(limit(at(19)), at(16, 42))).toEqual({ start: at(14), gone: 0.54 });
  expect(W.windowOf(limit(at(19)), at(12))).toBeNull(); // a longer window: its start is not known
  expect(W.windowOf(limit(at(19)), at(14) - 5000)?.gone).toBe(0); // a clock a little behind
  expect(W.windowOf(null, at(12))).toBeNull();
  expect(W.hourMarks(at(14))).toEqual([2, 3, 4, 5, 6].map((h, i) => ({ at: i / 5, label: String(h) })));
  expect(W.hourMarks(at(10, 30)).map((x: any) => [x.at, x.label])).toEqual([[0.1, "11"], [0.3, "12"], [0.5, "1"], [0.7, "2"], [0.9, "3"]]);
});

test("the window in words: where the pace leads, and nothing about it too early", () => {
  const say = (pct: number, now: number, reset = at(19)) => W.windowWords({ pct, reset }, now);
  expect(say(38, at(16, 42))).toBe("At this pace you end at about 70% when it resets at 7:00 PM.");
  expect(say(80, at(16, 30))).toBe("At this pace you run out at 5:07 PM. It resets at 7:00 PM.");
  for (const quiet of [say(9, at(14, 10)), say(0, at(17))]) expect(quiet).toBe("It resets at 7:00 PM.");
  expect(say(100, at(17))).toBe("Used up. It resets at 7:00 PM.");
  expect(say(12, at(9), at(19) + 2 * 86400000)).toBe("Resets Wednesday at 7:00 PM.");
  expect(W.windowWords(null, at(9))).toBe("No agent has reported its limit yet.");
});

function kit() {
  const el = (): any => {
    const calls: any[][] = [];
    const self: any = new Proxy({}, { get: (_t, k: string) => k === "calls" ? calls : (...a: any[]) => { if (k === "when") { if (a[0]) a[1](self); return self; } calls.push([k, ...a]); return self; } });
    return self;
  };
  const path = (): any => new Proxy({}, { get: (_t, _k, r) => () => r });
  return { el, path };
}
async function drawLook(over: Record<string, unknown> = {}) {
  const { el, path } = kit();
  const strip = (s: string) => s.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  const src = strip(await readShared("tokens.js")) + strip(await readShared("parts.js")) + strip(await read("astrolabe-cost/costlook.js"));
  const env = { ...cost, ...W, ...Draw, plain: (_t: any, id: string, label: string, press: unknown) => el().id(id).on_click(press).child(label), div: el, h_flex: el, v_flex: el, image: el, svg: el, PathBuilder: { fill: path, stroke: path }, Background: { linear_gradient: () => "gradient" } };
  (globalThis as any).window = { ...(globalThis as any).window, paint_path: () => el() };
  const { costLook } = new Function(...Object.keys(env), `${src}\nreturn { costLook };`)(...Object.values(env));
  const t = JSON.parse(await readFile(new URL("../../defaults/themes/astrolabe-dark.json", import.meta.url), "utf8")).colors;
  const went: string[] = [];
  const row = (address: string, context: number | null, helpers = 0) => ({ address, pane: `p-${address}`, space: "s1", name: `agent ${address}`, harness: "Codex", context, spend: 1.5, helpers });
  const view = costLook(t, {
    width: 1180, now: at(16, 42), limit: { pct: 38, reset: at(19), terminal: { program: { name: "Claude Code" } } }, rows: [row("t1", 81, 1), row("t2", null)],
    spend: 18.4, yesterday: 31.2, line: 40, input: "field", colors: { s1: "ansi6" }, go: (p: string) => went.push(p), ...over,
  });
  const all = (n: any): any[] => [n, ...n.calls.flatMap((c: any[]) => (c[0] === "child" ? [c[1]] : c[0] === "children" ? c[1] : []).flatMap((x: any) => (x?.calls ? all(x) : [])))];
  const words = all(view).flatMap((n) => n.calls.filter((c: any[]) => c[0] === "child" && typeof c[1] === "string").map((c: any[]) => c[1]));
  const byId = (id: string) => all(view).find((n) => n.calls.some((c: any[]) => c[0] === "id" && c[1] === id));
  return { words, byId, went, t };
}
test("the Usage pane: the window, today's spend and a row per agent; a row goes to its pane", async () => {
  const { words, byId, went, t } = await drawLook();
  for (const w of ["38%", "used of this window", "Usage, 38% · Claude Code", "Time, 54%", "2:00 PM", "7:00 PM", "Yesterday $31.20", "Runs on", "agent t1", "Codex", "81%", "$1.50", "1", "–"]) expect(words).toContain(w);
  byId("cost-row-t1").calls.find((c: any[]) => c[0] === "on_click")[1]();
  expect(went).toEqual(["p-t1"]);
  const fill = byId("cost-ctx-t1").calls.find((c: any[]) => c[0] === "child")[1].calls.find((c: any[]) => c[0] === "bg")[1];
  expect(fill).toBe(t.blocked); // past 80 %
});
test("the Usage pane: agents that report nothing are one line, until asked for", async () => {
  const { quietLine } = await loadMain(["quietLine"]);
  const rows = [["a", null, null], ["b", 40, null], ["c", null, 0], ["d", null, null]].map(([name, context, spend]) => ({ name, context, spend }));
  const say = (rows: any[], all = false) => { const q = quietLine(rows, all); return [q.rows.map((r: any) => r.name).join(""), q.words, q.label]; };
  expect(say(rows)).toEqual(["bc", "The other agents report no usage", "Show them"]); // $0 is a number
  expect(say(rows, true)).toEqual(["bcad", "The other agents report no usage", "Hide them"]);
  expect(say(rows.slice(0, 2))).toEqual(["b", "The other agent reports no usage", "Show it"]);
  expect(say([rows[0]])).toEqual(["", "Your agent reports no usage", "Show it"]);
  expect(say([rows[1]])).toEqual(["b", null, undefined]);
  let shown = 0;
  const { words, byId } = await drawLook({ rows: [], quiet: { words: "Your agents report no usage", label: "Show them", press: () => shown++ } });
  expect(words).toContain("Your agents report no usage");
  expect(words).not.toContain("No agents running.");
  byId("cost-quiet-show").calls.find((c: any[]) => c[0] === "on_click")[1]();
  expect(shown).toBe(1);
});
test("the Usage pane: the star hides the hour it stands at", async () => {
  expect((await drawLook()).words).toContain("5");
  expect((await drawLook({ now: at(17, 5) })).words).not.toContain("5");
});
test("the Usage pane: the window fits a pane of 260 px, with shallower sides", async () => {
  const width = (v: any) => v.byId("cost-window").calls.find((c: any[]) => c[0] === "w")[1];
  expect(width(await drawLook({ width: 260 }))).toBe(228);
  expect(width(await drawLook({ width: 480 }))).toBe(360);
  expect(width(await drawLook({ width: 1180 }))).toBe(400);
});
test("the Usage pane: a narrow one moves the program and helpers under the name; what nobody reports is a dash", async () => {
  const narrow = (await drawLook({ width: 480, history: "the history" })).words;
  expect(narrow).toContain("the history"); // FORK(spend): under this look too
  expect(narrow).toContain("Codex · 1 helper");
  expect(narrow).not.toContain("Runs on");
  const none = await drawLook({ limit: null, spend: null, yesterday: null, line: null, rows: [] });
  for (const w of ["–", "no limit reported", "No agents running."]) expect(none.words).toContain(w);
  expect(none.byId("cost-spend-bar")).toBeUndefined();
  // A reset days off: its start is not known, so no hours.
  const week = (await drawLook({ limit: { pct: 12, reset: at(19) + 2 * 86400000 } })).words;
  expect(week).toContain("12%");
  expect(week.some((w) => /^\d+(:\d\d [AP]M)?$/.test(w) && w !== "1")).toBe(false); // "1" is a row's helpers
  expect(none.words.some((w) => /^(0%|\$0\.00)/.test(w))).toBe(false);
});
