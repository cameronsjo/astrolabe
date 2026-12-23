// Pure rules for a revised plan (CAM-3221): what the pane remembers of the plans the person read,
// and which of them a new plan is a revision of. A session raises each version as a new item in
// one `review_dir` and removes the old one, so the app keeps its own copy, in one file under the
// app home. No host calls here, so the tests import it directly.
import { lineChanges } from "./plan.js";

export const readFileOf = (appHome) => `${appHome}/astrolabe/plans-read.json`;

// Per folder, the plan shown last and the one before it: reopening the new one still has something
// to compare with. The oldest folders go first past DIRS_MAX, or once the file would pass
// FILE_MAX characters (the app writes at most 1 MiB). A plan past TEXT_MAX
// isn't kept, and neither is what came before it: the next one has nothing to compare with.
export const DIRS_MAX = 20;
export const TEXT_MAX = 100000;
export const FILE_MAX = 300000;

// The remembered plans, newest folder last; anything that doesn't read as one is dropped.
export function parseRead(text) {
  let v = null;
  try { v = JSON.parse(text ?? "null"); } catch { /* starts over */ }
  return (Array.isArray(v?.dirs) ? v.dirs : []).filter((d) => typeof d?.dir === "string" && Array.isArray(d.reads))
    .map((d) => ({ dir: d.dir, reads: d.reads.filter((r) => typeof r?.id === "string" && typeof r.text === "string").map((r) => ({ ...r, notes: Array.isArray(r.notes) ? r.notes.filter((n) => typeof n?.text === "string" && ["string", "undefined"].includes(typeof n.quote)) : [] })) }));
}

// The same, with plan `read` ({ id, text }, and once answered { choice, notes }) shown last.
export function withRead(dirs, dir, read) {
  if (read.text.length > TEXT_MAX) return dirs.filter((d) => d.dir !== dir);
  const had = dirs.find((d) => d.dir === dir)?.reads ?? [];
  const same = had.find((r) => r.id === read.id);
  const reads = [...had.filter((r) => r.id !== read.id).slice(-1), { ...same, ...read }];
  const out = [...dirs.filter((d) => d.dir !== dir), { dir, reads }].slice(-DIRS_MAX);
  while (out.length > 1 && JSON.stringify(out).length > FILE_MAX) out.shift();
  return out;
}
export const readText = (dirs) => JSON.stringify({ v: 1, dirs });

const title = (s) => /^#\s+(.+)$/m.exec(s)?.[1].trim().toLowerCase() ?? null;
// Whether `after` revises `before`: the same title, or a fifth of its lines (headings and blank
// lines aside, since most plans share those) still there. One session also plans unrelated work.
export function revises(before, after) {
  if (title(before) && title(before) === title(after)) return true;
  const body = (s) => s.split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
  const a = new Set(body(before)), b = body(after);
  return b.length > 0 && b.filter((l) => a.has(l)).length / b.length >= 0.2;
}

// The plan to compare `text` (item `id`) with: the one shown before it in this folder, unless that
// one was approved (a plan after that is new work) or is about something else. Null: none.
export function previousRead(dirs, dir, id, text) {
  const before = (dirs.find((d) => d.dir === dir)?.reads ?? []).filter((r) => r.id !== id).at(-1);
  if (!before || before.choice === "approve" || !revises(before.text, text)) return null;
  return before;
}

// What changed, for the texts as the pane draws them: lineChanges, plus the changed parts of
// `after` as ranges (UTF-16 offsets, neighboring lines joined, blank lines left out).
export function compare(before, after) {
  const diff = lineChanges(before, after);
  const ranges = [];
  let at = 0;
  after.split("\n").forEach((line, i) => {
    const start = at;
    at += line.length + 1;
    if (!line.trim() || (diff.marks[i] ?? "same") === "same") return;
    const last = ranges.at(-1);
    if (last && last.end + 1 === start) last.end = start + line.length;
    else ranges.push({ start, end: start + line.length });
  });
  return { ...diff, ranges };
}

// The Changes view's lines from foldSame's rows, at most `max`: a run of changed lines reads as the
// old text, then the new.
export function changeLines(rows, max) {
  const lines = [];
  for (let i = 0; i < rows.length;) {
    const r = rows[i];
    if (r.kind === "fold" || r.kind === "same") { lines.push(r.kind === "fold" ? { id: `doc-change-${i}`, kind: "fold", count: r.count } : { id: `doc-change-${i}`, kind: "same", text: r.after }); i++; }
    else {
      let end = i; while (end < rows.length && !["same", "fold"].includes(rows[end].kind)) end++;
      for (const [side, kind, tag] of [["before", "removed", "old"], ["after", "added", "new"]])
        for (let k = i; k < end; k++) if (rows[k][side] !== null) lines.push({ id: `doc-change-${k}-${tag}`, kind, text: rows[k][side] });
      i = end;
    }
    if (lines.length > max) return { lines: lines.slice(0, max), more: true };
  }
  return { lines, more: false };
}

// The newest plan raised after item `id` that still waits, from reviewItems' rows; or null.
export function newerPlan(rows, id, raisedMs) {
  return (Array.isArray(rows) ? rows : []).filter((r) => r?.kind === "plan" && r.state === "open" && r.id !== id && typeof r.file === "string" && r.file.startsWith("/") && !/\.(epub|pdf)$/i.test(r.file) && Number.isFinite(r.raisedMs) && r.raisedMs > (raisedMs ?? 0))
    .sort((a, b) => a.raisedMs - b.raisedMs).at(-1) ?? null;
}
