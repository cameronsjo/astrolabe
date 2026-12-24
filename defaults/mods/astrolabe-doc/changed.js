// FORK(astrolabe-doc): pure rules for what changed in a doc since the person last read it
// (CAM-3217): the texts kept as read, the changed words as ranges of the drawn text, and how the
// person's own edits move the text they have read. No host calls here, so the tests import it.
import { lineChanges } from "./plan.js";

export const readDocsFile = (appHome) => `${appHome}/astrolabe/docs-read.json`;

// The docs read, newest last; the oldest go past DOCS_MAX. Past FILE_CHARS in all (the app writes at
// most 1 MiB) the oldest texts give way to their prints, and a doc longer than DOC_CHARS never has
// more: it can still say that it changed, not where.
export const DOCS_MAX = 400;
export const DOC_CHARS = 100000;
export const FILE_CHARS = 300000;

// A list of changes draws at most this many rows; past it, it says there is more.
export const ROWS_MAX = 600;
// Tints over new words, as alpha on the theme's `done`: at rest, and for the change stepped to.
export const TINT = "40";
export const STEPPED = "73";

// A text's length and FNV-1a hash, in place of a text too long to keep.
export function print(text) {
  let h = 2166136261;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619);
  return `${text.length}:${(h >>> 0).toString(16)}`;
}

// What to keep of a text as read: { text }, or { print } past DOC_CHARS.
export const asRead = (text) => (text.length > DOC_CHARS ? { print: print(text) } : { text });

// The kept docs from the file; anything that doesn't read as one is dropped.
export function parseDocs(json) {
  let v = null;
  try { v = JSON.parse(json ?? "null"); } catch { /* starts over */ }
  return (Array.isArray(v?.docs) ? v.docs : []).filter((d) => typeof d?.key === "string" && (typeof d.text === "string" || typeof d.print === "string"))
    .map(({ key, text, print }) => (typeof text === "string" ? { key, text } : { key, print }));
}
export const docsText = (docs) => JSON.stringify({ v: 1, docs });

// The same, with `read` (asRead's answer) as what was last read of doc `key`.
export function withDoc(docs, key, read) {
  const out = [...docs.filter((d) => d.key !== key), { key, ...read }].slice(-DOCS_MAX);
  let size = out.reduce((n, d) => n + JSON.stringify(d).length + 1, 20);
  for (let i = 0; i < out.length - 1 && size > FILE_CHARS; i++) {
    if (out[i].text === undefined) continue;
    const less = { key: out[i].key, print: print(out[i].text) };
    size -= JSON.stringify(out[i]).length - JSON.stringify(less).length;
    out[i] = less;
  }
  return out;
}

// Whether the strip would show for `text`, the doc `key` now: its lines or its front matter as Read
// draws them (`says(text)`, { plain, props }) are not those last read. A doc never opened has
// nothing unread.
export function unread(docs, key, text, says) {
  const had = docs.find((d) => d.key === key);
  if (!had) return false;
  if (had.text === undefined) return had.print !== print(text);
  if (had.text === text || text.length > DOC_CHARS) return had.text !== text;
  const drawn = (s) => { const { plain, props } = says(s); return JSON.stringify([plain.split(/\r\n?|\n/).map((l) => l.trimEnd()).filter(Boolean), props]); };
  return drawn(had.text) !== drawn(text);
}

// Words, code spans and the space between them. Joined, they are the line again.
const pieces = (line) => line.match(/`[^`]+`|[^\s`]+|\s+|`/g) ?? [];
// Pairs of pieces weighed for one line, and for a whole doc: past either, a line is marked whole.
const LINE_PAIRS = 40000;
const WORD_PAIRS = 200000;

// The new words of `after`, as [start, end] in it, or null when there is no room to weigh them.
function newWords(before, after, room) {
  const a = pieces(before), b = pieces(after), pairs = a.length * b.length;
  if (pairs > LINE_PAIRS || pairs > room.left) return null;
  room.left -= pairs;
  const L = Array.from({ length: a.length + 1 }, () => new Uint16Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) L[i][j] = a[i] === b[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1]);
  const out = [];
  let i = 0, at = 0;
  for (let j = 0; j < b.length; j++) {
    const start = at;
    at += b[j].length;
    while (i < a.length && a[i] !== b[j] && L[i + 1][j] >= L[i][j + 1]) i++;
    if (i < a.length && a[i] === b[j]) { i++; continue; }
    if (!b[j].trim()) continue;
    const last = out.at(-1);
    if (last && !after.slice(last[1], start).trim()) last[1] = at; else out.push([start, at]);
  }
  return out;
}

// The app walks the text once for every range on every draw. Past this many, each change is one
// range from its first new word to its last, and only the first RANGES_MAX changes are tinted; the
// strip still counts and steps through them all.
export const RANGES_MAX = 200;
function wholePlaces(ranges) {
  const out = [];
  for (const r of ranges) if (out.at(-1)?.place === r.place) out.at(-1).end = r.end; else out.push({ ...r });
  return out.slice(0, RANGES_MAX);
}

const filled = (line) => line !== null && line.trim() !== "";

// The words two lines are likened by: list markers, check boxes and table bars say nothing.
const MARKER = /^[\s>]*(?:(?:[-*+]|\d+[.)])\s+)?(?:\[[ xX]\]\s+)?/;
const likeWords = (line) => new Set(pieces(line.replace(MARKER, "")).filter((w) => /[\p{L}\p{N}]/u.test(w)));
// Shared words counted over a whole doc. Past it no more lines are paired: each is removed or added.
const LIKE_MAX = 200000;

// lineChanges' rows with each run of changes paired by likeness, in order: a "changed" row is one
// line reworded, set beside the removed line that has most of its words (half at least), and any
// other line is removed or added. Pairing by position alone would set a removed line beside a
// neighbor it has nothing to do with.
function likeRows(rows) {
  const out = [];
  let left = LIKE_MAX;
  for (let k = 0; k < rows.length;) {
    if (rows[k].kind === "same") { out.push(rows[k++]); continue; }
    const del = [], add = [];
    for (; k < rows.length && rows[k].kind !== "same"; k++) {
      if (rows[k].before !== null) del.push(rows[k].before);
      if (rows[k].after !== null) add.push(rows[k].after);
    }
    const having = new Map(); // each word, and the removed lines that have it, last first
    if (add.length) for (let d = del.length - 1; d >= 0; d--) for (const w of likeWords(del[d])) { const at = having.get(w); if (at) at.push(d); else having.set(w, [d]); }
    let i = 0;
    const gone = (to) => { while (i < to) out.push({ kind: "removed", before: del[i++], after: null }); };
    for (const after of add) {
      const words = having.size && left > 0 ? likeWords(after) : new Set(), shared = new Map();
      for (const w of words) for (const d of having.get(w) ?? []) { if (d < i || left-- <= 0) break; shared.set(d, (shared.get(d) ?? 0) + 1); }
      let best = -1, most = 0;
      for (const [d, n] of shared) if (n > most || (n === most && d < best)) { best = d; most = n; }
      if (best >= 0 && most * 2 >= words.size) { gone(best); out.push({ kind: "changed", before: del[i++], after }); }
      else out.push({ kind: "added", before: null, after });
    }
    gone(del.length);
  }
  return out;
}

// What changed from `before` to `after`, both as Read draws them, diagrams still as text:
//   places     where each change is, as an offset into `after`. Text only removed counts at the
//              line that follows it
//   ranges     the new words, as { start, end, place }: offsets into `after`, and which change
//   rewritten  most of what was read is gone, so marks would cover the doc: there are none
//   tooBig     too long to compare (plan.js LINES_MAX, PAIRS_MAX)
// Offsets are in UTF-16 units, as TextView counts.
export function changedIn(before, after) {
  const lines = lineChanges(before, after);
  if (lines.tooBig) return { places: [], ranges: [], rewritten: false, tooBig: true };
  const was = lines.rows.filter((r) => filled(r.before)).length, kept = lines.rows.filter((r) => r.kind === "same" && filled(r.before)).length;
  const rewritten = was >= 5 && kept < was * 0.4;
  const rows = rewritten ? lines.rows : likeRows(lines.rows), room = { left: WORD_PAIRS };
  // Where each line of `after` starts: its breaks may be two characters long.
  const starts = [0];
  for (const m of after.matchAll(/\r\n?|\n/g)) starts.push(m.index + m[0].length);
  const places = [], ranges = [], last = rows.filter((r) => r.after !== null).length - 1;
  const mark = (start, end, place) => {
    const before = ranges.at(-1);
    if (before?.place === place && !after.slice(before.end, start).trim()) before.end = end; else ranges.push({ start, end, place });
  };
  let line = 0;
  for (let k = 0; k < rows.length;) {
    if (rows[k].kind === "same") { line++; k++; continue; }
    const place = places.length;
    let first = null, seen = false;
    for (; k < rows.length && rows[k].kind !== "same"; k++) {
      const { kind, before: old, after: now } = rows[k];
      if (filled(old) || filled(now)) seen = true;
      if (now === null) continue;
      const start = starts[line++];
      if (!filled(now)) continue;
      first ??= start;
      if (rewritten) continue;
      const words = kind === "changed" ? newWords(old, now, room) : null;
      if (words) for (const [from, to] of words) mark(start + from, start + to, place);
      else mark(start + now.length - now.trimStart().length, start + now.trimEnd().length, place);
    }
    if (!seen) continue;
    let on = line; // text only removed: the next line with words in it, or the last line
    if (first === null) for (let next = k; next < rows.length && !filled(rows[next].after); next++) if (rows[next].after !== null) on++;
    places.push(first ?? starts[Math.max(0, Math.min(on, last))]);
  }
  return { places, ranges: ranges.length > RANGES_MAX ? wholePlaces(ranges) : ranges, rewritten, tooBig: false };
}

// The text that counts as read once the person has edited `was` into `now`: `read` with the same
// edit made. What they wrote is read, and so is a line they rewrote; the rest of what an agent
// changed stays unread. Texts too long to compare count as read whole.
export function withOwnEdit(read, was, now) {
  if (read === was) return now;
  const theirs = lineChanges(read, was), own = lineChanges(was, now);
  if (theirs.tooBig || own.tooBig) return now;
  const like = likeRows(theirs.rows);
  const out = [];
  let i = 0;
  const removed = () => { while (i < like.length && like[i].after === null) out.push(like[i++].before); };
  for (const row of own.rows) {
    if (row.before !== null) {
      removed();
      const line = like[i++]; // the same line of `was`, and what was read of it
      if (row.kind === "same") { if (line.before !== null) out.push(line.before); continue; }
    }
    if (row.after !== null) out.push(row.after);
  }
  removed();
  return out.join("\n");
}

// The ranges of a text in the one its diagrams were drawn into (doc.js diagramSwaps). A drawing has
// no words to mark.
export function inDiagrams(ranges, swaps) {
  if (!swaps.length) return ranges;
  const out = [];
  let s = 0, by = 0;
  for (const r of ranges) {
    while (s < swaps.length && swaps[s].to <= r.start) by += swaps[s++].by;
    let { start } = r, on = by;
    const upTo = (end) => { if (start < end) out.push({ ...r, start: start + on, end: end + on }); };
    // A run of new lines may hold blocks: the words on each side of a drawing are marked, and the
    // text of one that didn't draw, but not the app's note under it.
    for (let i = s; i < swaps.length && swaps[i].from < r.end; i++) {
      const { from, to, by: more, image } = swaps[i];
      if (!image && to > r.end) break;
      upTo(image ? from : to);
      start = to; on += more;
    }
    upTo(r.end);
  }
  return out;
}
// The same for one place. Inside a drawing it is the drawing.
export function placeInDiagrams(at, swaps) {
  let by = 0;
  for (const s of swaps) { if (at < s.from) break; if (at < s.to) return (s.image ? s.from : at) + by; by += s.by; }
  return at + by;
}

// The ranges of the whole text, in the text a zoom level draws of it (`folded`, fold.js's
// answer). A kept block starts as it does in the whole text; a mark past the point where they part
// is on words the level leaves out, so it isn't drawn. `upto` ends the block sooner, where a
// sentence Claude's picks leave out could start like the next one.
export function inFolded(ranges, whole, folded) {
  // A block's own text comes first; a second spot for it holds only its link.
  const out = [], spots = folded.spots.filter((spot, i, all) => spot.from !== all[i - 1]?.from);
  // How much of a spot's block the level keeps: worked out once for each spot, in order.
  let s = 0, known = -1, same = 0;
  const kept = (n) => {
    if (known === n) return same;
    known = n; same = 0;
    const spot = spots[n], most = Math.min(spot.upto, (spots[n + 1]?.from ?? whole.length) - spot.from, folded.text.length - spot.at);
    while (same < most && whole.charCodeAt(spot.from + same) === folded.text.charCodeAt(spot.at + same)) same++;
    return same;
  };
  for (const r of ranges) {
    while (s + 1 < spots.length && spots[s + 1].from <= r.start) s++;
    // A run of new lines may cross several blocks: each keeps its own start.
    for (let n = s; n < spots.length && spots[n].from < r.end; n++) {
      if (out.length >= RANGES_MAX) return out;
      const { from, at } = spots[n], start = Math.max(0, r.start - from), end = Math.min(r.end - from, kept(n));
      if (start < end) out.push({ ...r, start: at + start, end: at + end });
    }
  }
  return out;
}
