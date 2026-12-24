// FORK(astrolabe-home): the home view's dial, its pure parts: today's agent work as runs, and where
// each sits on a 24-hour face (noon on top, midnight at the foot). No herdr import, so
// scripts/fork/astrolabe-dial.test.ts runs each on plain values. main.js keeps the runs (the
// background copy); homelook.js draws them.

export const DAY_KEY = "astrolabe.day"; // shared: { day, at, runs: [{ a, s, held, from, to }] }, `to` null while it goes on, `at` the last look
const MAX_RUNS = 200;
// `at` is written this often, which also redraws the needle and the waits, on a quiet day too. A
// longer hole is time nobody looked: the app was closed, the computer slept, or another theme was on.
const BEAT_MS = 60000;
const HOLE_MS = 300000;
// A pause this short is the same run; a finished run this short isn't kept once it can't be joined.
const JOIN_MS = 120000;
const SHORT_MS = 30000;
// Arcs the face has room for, one track per agent.
export const TRACKS = 11;

const midnightOf = (ms) => { const d = new Date(ms); return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(); };

const isRun = (r) => r && typeof r === "object" && typeof r.a === "string" && typeof r.held === "boolean" && Number.isFinite(r.from) && (r.to === null || Number.isFinite(r.to));
// Today's runs out of shared state (any mod can write it): cut to today, the odd ones dropped.
export function runsOf(day, now) {
  const start = midnightOf(now);
  return (Array.isArray(day?.runs) ? day.runs.slice(0, MAX_RUNS) : []).filter(isRun)
    .filter((r) => r.from <= now && (r.to === null ? r.from >= start - 86400000 : r.to > start))
    .map((r) => ({ a: r.a, s: typeof r.s === "string" ? r.s : null, held: r.held, from: Math.max(start, r.from), to: r.to }));
}

// The next day record after one look at the agents ([{ address, space, status, since }]), or null
// when there is nothing to write. A run is a stretch an agent works, or waits for you (`held`).
export function nextDay(day, agents, now) {
  const start = midnightOf(now);
  const before = runsOf(day, now);
  let runs = before.map((r) => ({ ...r }));
  const kindOf = (a) => (a.status === "working" ? "work" : a.status === "blocked" ? "held" : null);
  // After a hole, a run goes on only if its agent has been at it since before; else it ended when
  // last seen, so the dial never shows work nobody saw.
  const looked = Number.isFinite(day?.at) ? day.at : now;
  if (now - looked > HOLE_MS) {
    const through = new Set(agents.filter((a) => kindOf(a) && Number.isFinite(a.since) && a.since <= looked).map((a) => `${kindOf(a)} ${a.address}`));
    for (const r of runs) if (r.to === null && !through.has(`${r.held ? "held" : "work"} ${r.a}`)) r.to = Math.max(r.from, looked);
  }
  const seen = new Set();
  for (const a of agents) {
    const kind = kindOf(a);
    seen.add(a.address);
    const open = runs.find((r) => r.a === a.address && r.to === null);
    if (open && kind && open.held === (kind === "held")) continue;
    // When its state changed, as the app knows it; else now.
    const at = Number.isFinite(a.since) ? Math.min(now, Math.max(start, open?.from ?? start, a.since)) : now;
    if (open) open.to = at;
    if (!kind) continue;
    const last = runs.findLast((r) => r.a === a.address && r.held === (kind === "held"));
    if (last && at - last.to < JOIN_MS && !runs.some((r) => r.a === a.address && r.from > last.from)) last.to = null;
    else runs.push({ a: a.address, s: a.space ?? null, held: kind === "held", from: at, to: null });
  }
  for (const r of runs) if (r.to === null && !seen.has(r.a)) r.to = now;
  runs = runs.filter((r) => r.to === null || r.to - r.from >= SHORT_MS || (r.to > r.from && now - r.to < JOIN_MS));
  // Too many: the shortest finished ones go, so the morning stays.
  if (runs.length > MAX_RUNS) {
    const length = (r) => (r.to === null ? Infinity : r.to - r.from);
    const keep = new Set([...runs].sort((x, y) => length(y) - length(x)).slice(0, MAX_RUNS));
    runs = runs.filter((r) => keep.has(r));
  }
  const same = runs.length === before.length && runs.every((r, i) => r.a === before[i].a && r.from === before[i].from && r.to === before[i].to && r.held === before[i].held);
  const beat = now - looked >= BEAT_MS;
  return same && day?.day === start && !beat ? null : { day: start, at: now, runs };
}

// Degrees clockwise from the top (noon) for a time of day: -180 at midnight up to 180.
export function angleOf(ms) {
  const d = new Date(ms);
  return (d.getHours() + d.getMinutes() / 60 + d.getSeconds() / 3600 - 12) * 15;
}

// The point `r` from (cx, cy) at `deg`.
export function polar(cx, cy, r, deg) {
  const a = ((deg - 90) * Math.PI) / 180;
  return [cx + r * Math.cos(a), cy + r * Math.sin(a)];
}

// Where each step of an arc from `a0` to `a1` ends, a quarter circle at most: a half circle drawn as
// one arc can round off into a flatter one, and a whole one can come out empty. Once round is the most.
export function quarters(a0, a1) {
  const span = Math.min(360, a1 - a0), n = Math.max(1, Math.ceil(span / 90));
  return Array.from({ length: n }, (_v, i) => a0 + (span * (i + 1)) / n);
}

// The arcs to draw: the agents that moved last, each on its own track from the rim in, those of one
// project beside each other. → [{ track, s, held, over, a0, a1 }], `over` for a finished run.
export function arcs(all, now) {
  const runs = all.filter((r) => r.to === null || r.to - r.from >= SHORT_MS);
  const latest = new Map();
  for (const r of runs) latest.set(r.a, Math.max(latest.get(r.a) ?? 0, r.to ?? now));
  const shown = [...latest].sort((x, y) => y[1] - x[1]).slice(0, TRACKS).map(([a]) => a);
  const spaces = [...new Set(runs.map((r) => r.s))];
  const home = new Map(runs.map((r) => [r.a, spaces.indexOf(r.s)]));
  shown.sort((x, y) => home.get(x) - home.get(y) || (x < y ? -1 : 1));
  return runs.filter((r) => shown.includes(r.a)).map((r) => {
    // Across the hour a clock change repeats, the end reads as before the start: use its length.
    const a0 = angleOf(r.from), end = r.to ?? now, a1 = angleOf(end) < a0 ? a0 + (end - r.from) / 240000 : angleOf(end);
    return { track: shown.indexOf(r.a), s: r.s, held: r.held, over: r.to !== null, a0, a1: Math.max(a1, a0 + 1.5) };
  });
}

// "Two need you": the count in words up to twelve, as a heading.
const WORDS = ["", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten", "Eleven", "Twelve"];
export function headline(n) {
  const count = Number.isInteger(n) && n > 0 ? Math.min(n, 999) : 0;
  if (!count) return "Nothing needs you";
  return `${WORDS[count] ?? count} ${count === 1 ? "needs" : "need"} you`;
}

// How the view splits its room: the list's width, and the dial's (0: no room for one).
export function split(width, height) {
  const list = Math.min(612, Math.max(420, Math.round(width * 0.54)));
  const dial = Math.min(480, width - list - 48, Math.round((height - 230) * (480 / 540)));
  return dial >= 260 ? { list, dial } : { list: Math.min(760, width), dial: 0 };
}

// Stars: [left %, top %, size px, opacity]. Fixed, so they don't jump between draws.
export const STARS = [
  [53, 7, 2, 0.5], [57, 31, 2, 0.35], [59, 14, 1, 0.7], [61, 58, 2, 0.35], [63, 4, 2, 0.5], [65, 22, 1, 0.7], [66, 70, 2, 0.35], [68, 11, 2, 0.5],
  [71, 3, 1, 0.7], [74, 8, 2, 0.35], [77, 74, 1, 0.5], [79, 5, 2, 0.5], [82, 12, 1, 0.7], [84, 2, 2, 0.35], [86, 69, 2, 0.35], [88, 7, 2, 0.7],
  [90, 17, 1, 0.5], [92, 4, 2, 0.5], [93, 30, 2, 0.35], [95, 12, 1, 0.7], [96, 47, 2, 0.5], [97, 22, 2, 0.35], [98, 62, 1, 0.7], [94, 58, 2, 0.35],
];
// The three four-point ones: [left %, top %, hue].
export const BRIGHT = [[96, 11, 1], [58, 66, 2], [95, 66, 0]];
