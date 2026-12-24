// FORK(astrolabe-doc): pure rules for what changed in a doc since the person last read it
// (CAM-3217): the texts kept as read, the changed words as ranges of the drawn text, and how the
// person's own edits move the text they have read. No host calls here, so the tests import it.
import { lineChanges } from "./plan.js";

export const readDocsFile = (appHome) => `${appHome}/astrolabe/docs-read.json`;

// The docs read, newest last. The oldest go first past DOCS_MAX, or once the file would pass
// FILE_CHARS (the app writes at most 1 MiB). A longer doc than DOC_CHARS keeps only its print: it
// can say that it changed, not where.
export const DOCS_MAX = 100;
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
  return (Array.isArray(v?.docs) ? v.docs : []).filter((d) => typeof d?.key === "string" && (typeof d.text === "string" || typeof d.print === "string"));
}
export const docsText = (docs) => JSON.stringify({ v: 1, docs });

// The same, with `read` (asRead's answer) as what was last read of doc `key`.
export function withDoc(docs, key, read) {
  const out = [...docs.filter((d) => d.key !== key), { key, ...read }].slice(-DOCS_MAX);
  let size = out.reduce((n, d) => n + JSON.stringify(d).length + 1, 20);
  while (out.length > 1 && size > FILE_CHARS) size -= JSON.stringify(out.shift()).length + 1;
  return out;
}

// Words, code spans and the space between them. Joined, they are the line again.
const pieces = (line) => line.match(/`[^`]+`|[^\s`]+|\s+|`/g) ?? [];
// Pairs of pieces weighed for one line, and for a whole doc: past either, a line is marked whole.
const LINE_PAIRS = 40000;
export const WORD_PAIRS = 200000;

// The new words of `after`, as [start, end] in it, when most of its words were in `before`; else
// null: the line was reworded, and marking it word by word would only speckle it.
function newWords(before, after, room) {
  const a = pieces(before), b = pieces(after), pairs = a.length * b.length;
  if (pairs > LINE_PAIRS || pairs > room.left) return null;
  room.left -= pairs;
  const L = Array.from({ length: a.length + 1 }, () => new Uint16Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) L[i][j] = a[i] === b[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1]);
  const out = [];
  let i = 0, at = 0, words = 0, kept = 0;
  for (let j = 0; j < b.length; j++) {
    const word = Boolean(b[j].trim()), start = at;
    at += b[j].length;
    while (i < a.length && a[i] !== b[j] && L[i + 1][j] >= L[i][j + 1]) i++;
    const same = i < a.length && a[i] === b[j];
    if (same) i++;
    if (!word) continue;
    words++;
    if (same) { kept++; continue; }
    const last = out.at(-1);
    if (last && !after.slice(last[1], start).trim()) last[1] = at; else out.push([start, at]);
  }
  return kept * 2 >= words ? out : null;
}

const filled = (line) => line !== null && line.trim() !== "";

// What changed from `before` to `after`, both as Read draws them:
//   places     where each change is, as an offset into `after`. Text only removed counts at the
//              line that follows it
//   ranges     the new words, as { start, end, place }: offsets into `after`, and which change
//   rewritten  most of what was read is gone, so marks would cover the doc: there are none
//   tooBig     too long to compare (plan.js LINES_MAX, PAIRS_MAX)
// Offsets are in UTF-16 units, as TextView counts.
export function changedIn(before, after) {
  const { rows, tooBig } = lineChanges(before, after);
  if (tooBig) return { places: [], ranges: [], rewritten: false, tooBig: true };
  const was = rows.filter((r) => filled(r.before)).length, kept = rows.filter((r) => r.kind === "same" && filled(r.before)).length;
  const rewritten = was >= 5 && kept < was * 0.4;
  // Where each line of `after` starts: its breaks may be two characters long.
  const starts = [0];
  for (const m of after.matchAll(/\r\n?|\n/g)) starts.push(m.index + m[0].length);
  const places = [], ranges = [], room = { left: WORD_PAIRS };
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
      if (rewritten || now.startsWith("![Mermaid diagram](data:")) continue; // a drawing has no words to mark
      const words = kind === "changed" && filled(old) ? newWords(old, now, room) : null;
      if (words) for (const [from, to] of words) ranges.push({ start: start + from, end: start + to, place });
      else {
        const lead = now.length - now.trimStart().length;
        ranges.push({ start: start + lead, end: start + now.trimEnd().length, place });
      }
    }
    if (!seen) continue;
    let next = k; // text only removed: the next line with words in it, or the last line
    while (next < rows.length && !filled(rows[next].after)) next++;
    const on = rows.slice(k, next).filter((r) => r.after !== null).length;
    places.push(first ?? starts[Math.max(0, Math.min(line + on, rows.filter((r) => r.after !== null).length - 1))]);
  }
  return { places, ranges, rewritten, tooBig: false };
}

// The text that counts as read once the person has edited `was` into `now`: `read` with the same
// edit made. What they wrote is read, and so is a line they rewrote; the rest of what an agent
// changed stays unread. Texts too long to compare count as read whole.
export function withOwnEdit(read, was, now) {
  if (read === was) return now;
  const theirs = lineChanges(read, was), own = lineChanges(was, now);
  if (theirs.tooBig || own.tooBig) return now;
  const out = [];
  let i = 0;
  const removed = () => { while (i < theirs.rows.length && theirs.rows[i].after === null) out.push(theirs.rows[i++].before); };
  for (const row of own.rows) {
    if (row.before !== null) {
      removed();
      const line = theirs.rows[i++]; // the same line of `was`, and what was read of it
      if (row.kind === "same") { if (line.before !== null) out.push(line.before); continue; }
    }
    if (row.after !== null) out.push(row.after);
  }
  removed();
  return out.join("\n");
}

// The ranges and places of the whole text, in the text a zoom level draws of it (`folded`, fold.js's
// answer). A kept block starts as it does in the whole text; a mark past the point where they part
// is on words the level leaves out, so it isn't drawn.
export function inFolded(ranges, whole, folded) {
  const out = [];
  let s = 0, known = -1, same = 0;
  for (const r of ranges) {
    while (s + 1 < folded.spots.length && folded.spots[s + 1].from <= r.start) s++;
    const spot = folded.spots[s];
    if (!spot || spot.from > r.start) continue;
    if (known !== s) {
      known = s; same = 0;
      const most = Math.min((folded.spots[s + 1]?.from ?? whole.length) - spot.from, folded.text.length - spot.at);
      while (same < most && whole.charCodeAt(spot.from + same) === folded.text.charCodeAt(spot.at + same)) same++;
    }
    const start = r.start - spot.from, end = Math.min(r.end - spot.from, same);
    if (start < end) out.push({ ...r, start: spot.at + start, end: spot.at + end });
  }
  return out;
}
