// FORK(astrolabe-cost): what the cost chip, the Cost pane and the pane header's context chip
// read (CAM-2386). Pure: no herdr import, so every rule here is tested in bun without a host.
// Byte-for-byte copies live in astrolabe-tabs, sheet-pane, astrolabe-asks and astrolabe-projects
// (mods can't import each other); scripts/fork/astrolabe-cost.test.ts pins them equal. Change
// this file, then copy it.
//
// The feed is four terminal labels a harness's status line sets, as `cache_until` is
// (`hc label <terminal> context_pct=42 cost_usd=3.10 limit_pct=72 limit_reset=1765120200`):
//   context_pct   context window used, 0 to 100
//   cost_usd      this session's spend so far, in US dollars
//   limit_pct     the rate-limit window used, 0 to 100
//   limit_reset   when that window resets, Unix seconds
// Claude Code hands its status line all four (`context_window.used_percentage`,
// `cost.total_cost_usd`, `rate_limits.five_hour.used_percentage` and `.resets_at`). A harness that
// sets none shows a dash, never a zero. Any process can set a label, so each value must parse
// as a plain number in range, or it counts as not reported.

// A pane header shows context only past this (the design's rule).
export const CONTEXT_SHOWN_ABOVE = 80;
// Pace and spend turn the warning color at these. Limits warn; they never block work.
export const PACE_WARN = 80;
export const PACE_URGENT = 95;
// Claude Code's rate-limit window. Used only to guess when the pace runs out.
export const WINDOW_MS = 5 * 3600 * 1000;
// The ledger keeps at most this many sessions per day; past it, the oldest go.
export const LEDGER_MAX = 400;
export const DASH = "–";
// Shared keys: the background copy writes the ledger; the person sets the daily line.
export const LEDGER_KEY = "astrolabe.cost.ledger";
export const LINE_KEY = "astrolabe.cost.dailyLine";

const raw = (terminal, key) => {
  const v = terminal?.labels?.[key];
  return typeof v === "string" ? v.trim() : typeof v === "number" ? String(v) : null;
};
const PERCENT = /^\d{1,3}(\.\d{1,4})?$/;
const DOLLARS = /^\d{1,7}(\.\d{1,8})?$/;
const SECONDS = /^\d{1,11}$/;

// 0 to 100, or null.
export function percentLabel(terminal, key) {
  const v = raw(terminal, key);
  if (v === null || !PERCENT.test(v)) return null;
  const n = Number(v);
  return n <= 100 ? n : null;
}

// This terminal's context used, 0 to 100, or null.
export const contextOf = (terminal) => percentLabel(terminal, "context_pct");

// This session's spend so far in dollars, or null.
export function spendOf(terminal) {
  const v = raw(terminal, "cost_usd");
  return v !== null && DOLLARS.test(v) ? Number(v) : null;
}

// This terminal's rate-limit window { pct, reset (ms) }, or null. A window whose reset has passed
// is over: it tells nothing about now. A reset more than 8 days out is not a real window.
export function limitOf(terminal, now) {
  const pct = percentLabel(terminal, "limit_pct");
  const r = raw(terminal, "limit_reset");
  if (pct === null || r === null || !SECONDS.test(r)) return null;
  const reset = Number(r) * 1000;
  return reset > now && reset - now <= 8 * 86400000 ? { pct, reset } : null;
}

// The fullest window any terminal reports, with its terminal, or null. Rate limits are per
// account, so several sessions report the same window; the fullest is the safe one to show.
export function pace(terminals, now) {
  let best = null;
  for (const t of Array.isArray(terminals) ? terminals : []) {
    const l = limitOf(t, now);
    if (l && (!best || l.pct > best.pct)) best = { ...l, terminal: t };
  }
  return best;
}

// When the window runs out at this pace (ms), or null when it won't before it resets.
export function runsOutAt(limit, now) {
  if (!limit || limit.pct <= 0) return null;
  const start = limit.reset - WINDOW_MS;
  const used = now - start;
  if (used <= 0) return null;
  const out = now + ((100 - limit.pct) * used) / limit.pct;
  return out < limit.reset ? out : null;
}

// Local day as YYYY-MM-DD.
export function dayOf(ms) {
  const d = new Date(ms);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

// Dollars a ledger may hold: what a label may say (DOLLARS), else 0.
const clean = (v) => (Number.isFinite(v) && v >= 0 && v < 1e7 ? v : 0);
const SAFE_KEY = /^[A-Za-z0-9/_.:-]{1,64}$/;
// A ledger from shared state, or null when it isn't one (any mod can write shared state). Its
// sessions sit in a prototype-free map, and only address-shaped keys are kept.
function valid(l) {
  if (!l || typeof l !== "object" || l.v !== 1 || typeof l.day !== "string") return null;
  const seen = l.seen && typeof l.seen === "object" && !Array.isArray(l.seen) ? l.seen : {};
  const out = { v: 1, day: l.day, closed: clean(l.closed), yesterday: Number.isFinite(l.yesterday) ? clean(l.yesterday) : null, seen: Object.create(null) };
  for (const [k, e] of Object.entries(seen)) if (SAFE_KEY.test(k) && e && typeof e === "object") out.seen[k] = { base: clean(e.base), last: clean(e.last) };
  return out;
}

// The ledger, or null when it is not one or (with `now`) is from another day: the background
// copy not running reads as nothing reported, not as old numbers.
function today(ledger, now) {
  const l = valid(ledger);
  return l && (now === undefined || l.day === dayOf(now)) ? l : null;
}

// Yesterday's total from a ledger, or null.
export const spentYesterday = (ledger, now) => today(ledger, now)?.yesterday ?? null;

// Whether two shared values hold the same ledger, whatever order their keys came back in
// (shared state round-trips through the host, which may sort them).
export function sameLedger(a, b) {
  const x = valid(a), y = valid(b);
  if (!x || !y) return x === y;
  if (x.day !== y.day || x.closed !== y.closed || x.yesterday !== y.yesterday) return false;
  const kx = Object.keys(x.seen), ky = Object.keys(y.seen);
  return kx.length === ky.length && kx.every((k) => k in y.seen && x.seen[k].base === y.seen[k].base && x.seen[k].last === y.seen[k].last);
}

// Spend today from a ledger, or null when no session reported spend today. Each sum the ledger
// holds is under $10M, and so is the total shown.
export function spentToday(ledger, now) {
  const l = today(ledger, now);
  if (!l) return null;
  const parts = Object.values(l.seen);
  if (!parts.length && !l.closed) return null;
  return Math.min(9999999.99, parts.reduce((sum, e) => sum + Math.max(0, e.last - e.base), l.closed));
}

// One session's spend today, or null when it reported none.
export function sessionToday(ledger, address, now) {
  const l = today(ledger, now);
  const e = l && typeof address === "string" && Object.hasOwn(l.seen, address) ? l.seen[address] : null;
  return e ? Math.max(0, e.last - e.base) : null;
}

// The next ledger from this tick's terminals. A session's spend is cumulative and resets with the
// session (Claude Code's /clear), so the ledger keeps, per terminal, the value at the start of
// the day (`base`) and the last value seen (`last`); today is the sum of last - base, plus what
// sessions spent before a reset (`closed`). A terminal that goes missing keeps its share for the
// day: the app restarting shows no terminals for a moment, and dropping them would count them
// twice. A day change carries the last values over as the new bases. A terminal the ledger first
// sees counts from zero: its whole spend is today's (true for a session started today; a session
// that ran past midnight with the app closed counts its yesterday too). Keyed by address: a new
// session that reuses a closed one's address and starts at or above its last spend reads as the
// same session, so the old one's spend is undercounted (rare; addresses rarely come back).
export function advance(ledger, terminals, now) {
  const day = dayOf(now);
  let l = valid(ledger);
  if (!l) l = { v: 1, day, closed: 0, yesterday: null, seen: Object.create(null) };
  else if (l.day !== day) {
    const total = spentToday(l);
    const seen = Object.create(null);
    for (const [k, e] of Object.entries(l.seen)) seen[k] = { base: e.last, last: e.last };
    l = { v: 1, day, closed: 0, yesterday: total, seen };
  }
  for (const t of Array.isArray(terminals) ? terminals : []) {
    const s = spendOf(t);
    const key = t?.address;
    if (s === null || typeof key !== "string" || !SAFE_KEY.test(key)) continue;
    const e = Object.hasOwn(l.seen, key) ? l.seen[key] : null;
    if (!e) l.seen[key] = { base: 0, last: s };
    else if (s < e.last) {
      l.closed += Math.max(0, e.last - e.base);
      l.seen[key] = { base: 0, last: s };
    } else l.seen[key] = { base: e.base, last: s };
  }
  const keys = Object.keys(l.seen);
  for (const k of keys.slice(0, Math.max(0, keys.length - LEDGER_MAX))) {
    l.closed += Math.max(0, l.seen[k].last - l.seen[k].base);
    delete l.seen[k];
  }
  return l;
}

// The daily line the person set, or null.
export function dailyLine(value) {
  const n = Number(value);
  return Number.isFinite(n) && n > 0 && n < 1e7 ? n : null;
}

// "$12" in the chip (whole dollars from $10), "$12.40" in the pane.
export function money(v, short = false) {
  if (v === null || v === undefined || !Number.isFinite(v)) return DASH;
  return short && v >= 10 ? `$${Math.round(v)}` : `$${v.toFixed(2)}`;
}

export const percent = (v) => (v === null || v === undefined || !Number.isFinite(v) ? DASH : `${Math.round(v)}%`);

// "3:10 pm", local time.
export function clock(ms) {
  const d = new Date(ms);
  const h = d.getHours();
  return `${h % 12 || 12}:${String(d.getMinutes()).padStart(2, "0")} ${h < 12 ? "am" : "pm"}`;
}

// The chip's words: "72% · $12", a dash for what no harness reports.
export const chipText = (limit, spend) => `${percent(limit?.pct)} · ${money(spend, true)}`;

// The warning step a pace or spend is at: 0 none, 1 warn, 2 urgent.
export const paceStep = (pct) => (pct === null || pct === undefined ? 0 : pct >= PACE_URGENT ? 2 : pct >= PACE_WARN ? 1 : 0);

// The pane header's context chip text, or null below the line.
export function contextChip(terminal) {
  const c = contextOf(terminal);
  return c !== null && c > CONTEXT_SHOWN_ABOVE ? `Context ${Math.round(c)}%` : null;
}
