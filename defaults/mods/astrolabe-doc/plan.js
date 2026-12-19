// Pure rules for a plan the Doc pane reviews (CAM-3220, CAM-3221): the waiting strip, the
// answer a review item gets, and what changed between the version read and the one shown.
// No host calls here, so the tests import it directly.

// Notes the person pins to quotes. A quote is cut to this many characters, the
// bridge's limit (it cuts longer ones), and at most this many notes go in one answer.
export const QUOTE_MAX = 400;
export const NOTE_MAX = 2000;
export const NOTES_MAX = 50;

// The strip under the tabs, by the item's state (docs/fork/review-items.md § States). `level`
// picks the color: wait (gold), sent (green), ended (red). Null: no strip.
export function reviewStrip(state, { minutes = 0, version = 1, changes = 0, notes = 0 } = {}) {
  const ago = minutes < 1 ? "just now" : `${Math.round(minutes)} min`;
  switch (state) {
    case "open":
      return version > 1
        ? { level: "sent", title: `Revised plan · v${version}`, detail: changes ? `${changes} change${changes === 1 ? "" : "s"} since you read v${version - 1} · Claude is waiting` : "Claude is waiting" }
        : { level: "wait", title: "Claude is waiting", detail: `for your answer · ${ago}` };
    case "answered": return { level: "sent", title: notes ? `Sent · with ${notes} note${notes === 1 ? "" : "s"}` : "Sent", detail: "Claude hasn't taken it yet" };
    case "delivered": return { level: "sent", title: "Claude took your answer", detail: null };
    case "superseded": return { level: "wait", title: "This plan changed while you read", detail: "Answers are off. Show the new version to answer it." };
    case "orphaned": return { level: "ended", title: "Claude's session ended", detail: "Nothing can be sent." };
    case "expired": return { level: "ended", title: "Claude stopped waiting", detail: "To act, ask Claude in its terminal." };
    case "closed": return { level: "ended", title: "Cleared", detail: null };
    case "stuck": return { level: "ended", title: "This plan can't take an answer", detail: "Claude has to raise it again." };
    default: return null;
  }
}

// Only an open item takes an answer.
export const canAnswer = (state) => state === "open";

// The fields of an answer (the app adds v, run, sha and the time). Notes with no text are
// dropped; with none left, approve_notes is a plain approve. Feedback without notes is allowed:
// it tells Claude to keep planning.
export function answerFields(choice, notes = []) {
  const kept = notes
    .map((n) => ({ quote: typeof n.quote === "string" ? n.quote.replaceAll("\u2060", "").trim().slice(0, QUOTE_MAX) : "", text: typeof n.text === "string" ? n.text.trim().slice(0, NOTE_MAX) : "" }))
    .filter((n) => n.text)
    .slice(0, NOTES_MAX)
    .map((n) => (n.quote ? n : { text: n.text }));
  if (choice === "approve") return { choice: "approve" };
  if (choice === "approve_notes") return kept.length ? { choice: "approve_notes", notes: kept } : { choice: "approve" };
  if (choice === "feedback") return kept.length ? { choice: "feedback", notes: kept } : { choice: "feedback" };
  return null;
}

// Whether an old note's quote still reads in the new text, ignoring spacing.
const squash = (s) => s.replace(/\s+/g, " ").trim().toLowerCase();
export function noteFate(note, text) {
  if (!note?.quote) return "general";
  return squash(text ?? "").includes(squash(note.quote)) ? "still there" : "changed";
}

// Line changes from `before` to `after`, by longest common subsequence of trimmed lines.
// Returns one mark per line of `after`: "same", "added" (past the lines removed at that spot)
// or "changed" (paired with a removed line), and side-by-side rows for the Changes view.
// Past LINES_MAX lines on either side it gives up and marks nothing (`tooBig`).
export const LINES_MAX = 2000;
export function lineChanges(before, after) {
  const a = (before ?? "").split(/\r\n?|\n/), b = (after ?? "").split(/\r\n?|\n/);
  if (a.length > LINES_MAX || b.length > LINES_MAX) return { marks: b.map(() => "same"), rows: [], changes: 0, tooBig: true };
  const key = (s) => s.trim();
  const n = a.length, m = b.length;
  // lcs[i][j]: common length of a[i..] and b[j..]; one row of m+1 per i.
  const lcs = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--)
    lcs[i][j] = key(a[i]) === key(b[j]) ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
  const rows = [], marks = new Array(m).fill("same");
  let i = 0, j = 0, changes = 0;
  while (i < n || j < m) {
    if (i < n && j < m && key(a[i]) === key(b[j])) { rows.push({ kind: "same", before: a[i], after: b[j] }); i++; j++; continue; }
    // A run of removed and added lines between two common ones is one change.
    const del = [], add = [];
    while (i < n && (j >= m || lcs[i + 1][j] >= lcs[i][j + 1]) && !(j < m && key(a[i]) === key(b[j]))) del.push(a[i++]);
    while (j < m && (i >= n || lcs[i][j + 1] > lcs[i + 1][j]) && !(i < n && key(a[i]) === key(b[j]))) { marks[j] = add.length < del.length ? "changed" : "added"; add.push(b[j++]); }
    if (!del.length && !add.length) break; // cannot happen; guards an endless loop
    const blank = (l) => !l.trim();
    if (![...del, ...add].every(blank)) changes++;
    for (let k = 0; k < Math.max(del.length, add.length); k++)
      rows.push({ kind: k < del.length && k < add.length ? "changed" : k < del.length ? "removed" : "added", before: del[k] ?? null, after: add[k] ?? null });
  }
  return { marks, rows, changes, tooBig: false };
}

// Runs of `same` rows longer than `keep` lines on each side fold to one row saying how many.
export function foldSame(rows, keep = 1) {
  const out = [];
  for (let k = 0; k < rows.length;) {
    if (rows[k].kind !== "same") { out.push(rows[k++]); continue; }
    let end = k; while (end < rows.length && rows[end].kind === "same") end++;
    const run = end - k, head = k === 0 ? 0 : keep, tail = end === rows.length ? 0 : keep;
    if (run > head + tail + 1) {
      out.push(...rows.slice(k, k + head), { kind: "fold", count: run - head - tail }, ...rows.slice(end - tail, end));
    } else out.push(...rows.slice(k, end));
    k = end;
  }
  return out;
}
