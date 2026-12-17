// FORK(review-items): review items a session raised (docs/fork/review-items.md), for Needs you.
// A session names its folder with its terminal's `review_dir` label. The background copy reads
// every such folder with reviewItems (off the UI thread) and publishes the rows as shared
// "astrolabe.reviews"; the Asks panel (astrolabe-asks) draws them and answers them.
// Nothing here writes an answer.

export const REVIEW_LABEL = "review_dir";

// At most this many folders are read, so a flood of labels can't stall the scan.
export const MAX_DIRS = 16;
// At most this many rows are published, waiting ones first; the Asks panel lists the same cap.
export const MAX_ROWS = 64;

// A delivered item stays listed as "Sent" this long, so the person sees it landed.
export const SENT_LINGER_MS = 5 * 60 * 1000;

// The folders to read: one per `review_dir` label on a terminal on this computer (an address
// with a machine prefix is another machine's, whose files this app can't read). A label is
// taken only as an absolute path; the reader checks it again. `waiting` is whether a live
// terminal still names the folder: only then can an item take an answer.
export function reviewDirs(list) {
  const byDir = new Map();
  for (const t of Array.isArray(list) ? list : []) {
    const dir = t?.labels?.[REVIEW_LABEL];
    const address = t?.address;
    if (typeof address !== "string" || !address || address.includes("/")) continue;
    if (typeof dir !== "string" || !dir.startsWith("/") || dir.length > 4096) continue;
    const live = t.state === "live";
    const had = byDir.get(dir);
    // Two live terminals name one folder: neither is the session's for sure, so no agent gets
    // the Doc pane's notes for its items.
    if (had && live && had.waiting) had.terminal = null;
    else if (!had || (live && !had.waiting)) byDir.set(dir, { dir, terminal: address, waiting: live });
  }
  return [...byDir.values()].sort((a, b) => (a.dir < b.dir ? -1 : a.dir > b.dir ? 1 : 0)).slice(0, MAX_DIRS);
}

const KINDS = new Set(["plan", "slate", "findings", "risk", "handoff"]);
const ASKS = new Set(["approval", "taste", "hands"]);
const URGENCY = new Set(["blocking", "soon", "fyi"]);
// What a row is listed as: waiting on the person, or changed since (answered, superseded,
// expired, orphaned, stuck, and delivered for a few minutes). Closed and refused rows go.
const SHOWN = new Set(["open", "answered", "delivered", "superseded", "expired", "orphaned", "stuck"]);

// One folder's rows as the pane needs them. `seen` maps each row's key (`review:<id>@<dir>`) to when this copy first saw
// the item delivered; it is updated here, and a delivered item drops out SENT_LINGER_MS later.
export function rowsOf(scan, at, now, seen) {
  const out = [];
  for (const r of Array.isArray(scan?.rows) ? scan.rows : []) {
    if (!r || typeof r.id !== "string" || !SHOWN.has(r.state) || !KINDS.has(r.kind)) continue;
    const key = `review:${r.id}@${at.dir}`;
    if (r.state === "delivered") {
      if (!seen.has(key)) seen.set(key, now);
      if (now - seen.get(key) > SENT_LINGER_MS) continue;
    }
    out.push({
      key,
      dir: at.dir,
      terminal: at.terminal,
      waiting: at.waiting,
      id: r.id,
      state: r.state,
      kind: r.kind,
      ask: ASKS.has(r.ask) ? r.ask : "taste",
      urgency: URGENCY.has(r.urgency) ? r.urgency : "soon",
      title: typeof r.title === "string" ? r.title : r.id,
      file: typeof r.file === "string" ? r.file : null,
      raisedMs: Number.isFinite(r.raisedMs) ? r.raisedMs : 0,
      expiresMs: Number.isFinite(r.expiresMs) ? r.expiresMs : null,
    });
  }
  return out;
}

// Waiting first (blocking, then soon, then fyi), oldest first within each; then the changed ones,
// newest first.
const RANK = { blocking: 0, soon: 1, fyi: 2 };
export function sortRows(rows) {
  const waiting = (r) => r.state === "open";
  return [...rows].sort((a, b) => {
    if (waiting(a) !== waiting(b)) return waiting(a) ? -1 : 1;
    if (waiting(a)) return RANK[a.urgency] - RANK[b.urgency] || a.raisedMs - b.raisedMs || (a.key < b.key ? -1 : 1);
    return b.raisedMs - a.raisedMs || (a.key < b.key ? -1 : 1);
  });
}

// How many rows wait on the person: what the badge and Needs you count add.
export const openCount = (rows) => (Array.isArray(rows) ? rows : []).filter((r) => r?.state === "open").length;

// Reads every folder once. `read(dir, waiting)` is reviewItems. A folder that can't be read
// keeps its last rows (`last`, by dir), so one failed read never empties the list.
export async function scanAll(dirs, read, last, now, seen) {
  const out = new Map();
  for (const at of dirs) {
    try {
      out.set(at.dir, rowsOf(await read(at.dir, at.waiting), at, now, seen));
    } catch {
      // Keep the items, but who owns the folder comes from this scan: a second terminal naming it
      // since the last read makes it nobody's.
      if (last?.has(at.dir)) out.set(at.dir, last.get(at.dir).map((r) => ({ ...r, terminal: at.terminal, waiting: at.waiting })));
    }
  }
  // Forget lingering items whose folder is no longer listed.
  for (const key of [...seen.keys()]) if (!out.has(key.slice(key.indexOf("@") + 1))) seen.delete(key);
  return out;
}

// The items waiting on the person, as the needs-you pane lists them where the Asks panel isn't
// on the layout. Read back from shared "astrolabe.reviews", which any mod can write, so each row
// is checked again, by the Asks panel's reviewRows rules (astrolabe-asks/rows.js).
const PANE_ID = /^[a-z0-9-]{1,64}$/; // review.rs is_id
// Hidden characters, as the Asks panel's clean() and review.rs hidden() list them.
const HIDDEN = /[\p{Cc}\p{Cf}\p{Cs}\u00ad\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u2028\u2029\u2800\u3164\uffa0\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/gu;
// Stricter than the Asks panel's ADDRESS: no "/", since another machine's terminal can't be focused here.
const PANE_ADDRESS = /^[A-Za-z0-9_][A-Za-z0-9_.:-]{0,127}$/; // a terminal on this computer
const absolute = (p) => typeof p === "string" && p.startsWith("/") && !/^\/[\\/]/.test(p) && p.length <= 4096 && !p.split(/[\\/]/).includes("..");
export const REVIEW_LABELS = { plan: "Plan", slate: "Questions", findings: "Findings", risk: "Risk", handoff: "Handoff" };
export function paneReviews(value) {
  const out = [];
  const seen = new Set();
  for (const o of Array.isArray(value?.rows) ? value.rows : []) {
    if (out.length >= MAX_ROWS) break;
    if (!o || o.state !== "open" || !absolute(o.dir) || !PANE_ID.test(String(o.id ?? "")) || !Object.hasOwn(REVIEW_LABELS, o.kind)) continue;
    const key = `review:${o.id}@${o.dir}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push({
      key, dir: o.dir, id: o.id, kind: o.kind,
      title: typeof o.title === "string" ? o.title.replace(HIDDEN, " ").replace(/\s+/g, " ").trim().slice(0, 120) : "",
      file: absolute(o.file) ? o.file : null,
      terminal: PANE_ADDRESS.test(String(o.terminal ?? "")) ? o.terminal : null,
      blocking: o.urgency === "blocking",
      raisedMs: Number.isFinite(o.raisedMs) && o.raisedMs > 0 ? o.raisedMs : null,
    });
  }
  return out;
}

// "2 min", "3 h", "4 d": how long an item has waited.
export function waitedLabel(ms) {
  const m = Math.max(0, Math.floor((Number(ms) || 0) / 60000));
  if (m < 1) return "just now";
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  return h < 48 ? `${h} h` : `${Math.floor(h / 24)} d`;
}
