// Pure rules for a plan the Doc pane reviews (CAM-3220, CAM-3221): the waiting strip, the
// answer a review item gets, and what changed between the version read and the one shown.
// No host calls here, so the tests import it directly.

// Notes the person pins to quotes. A quote is cut to this many characters, the
// bridge's limit (it cuts longer ones), and at most this many notes go in one answer.
export const QUOTE_MAX = 400;
export const NOTE_MAX = 2000;
export const NOTES_MAX = 50;

// The review item this pane shows, from its props: { dir, id }, or null when it was opened on a
// plain doc or the props aren't an item's (the rules of decisions/slate.js reviewItemOf).
const REVIEW_ID = /^[a-z0-9-]{1,64}$/;
export function reviewItemOf(p) {
  const dir = p?.review_dir, id = p?.review_id;
  if (typeof dir !== "string" || !dir.startsWith("/") || /^\/[\\/]/.test(dir) || dir.length > 4096 || dir.split(/[\\/]/).includes("..")) return null;
  if (typeof id !== "string" || !REVIEW_ID.test(id)) return null;
  return { dir, id };
}

// The mark for a code block that holds `lines` whatever fences they have themselves.
const fenceFor = (lines) => "`".repeat(lines.reduce((n, l) => Math.max(n, (/`{3,}/.exec(l)?.[0].length ?? 0) + 1), 3));
// An item's text exactly as it was raised, drawn as one code block: the Source view.
export function sourceText(text) {
  const all = text.replace(/\r\n?/g, "\n").split("\n");
  const mark = fenceFor(all);
  return [mark, ...all, mark].join("\n");
}

// An item's markdown for Read, with what Read would leave out drawn as text, since an answer covers
// all of it. Front matter (which Read turns into a few cut chips) becomes a code block, and so does
// a section between two rules at the very top, which reads the same. Link definitions
// (`[//]: # (text)` is a common comment) and footnotes show as written, and so do links by name and
// `$$` math; table cells past the header's last column join that column. This reads lines, not
// markdown, so a rare form can still slip by: the Source view shows every character.
const NESTED = "(?:[ \\t]*(?:>|[-*+][ \\t]|\\d{1,9}[.)][ \\t]))*[ \\t]*"; // a line's quote and list marks
const DEFINITION = new RegExp(`^(${NESTED})\\[(?=(?:\\\\.|[^\\]\\\\])+\\]:)`);
const MATH = new RegExp(`^(${NESTED})(\\${"$"}{2,})`);
const FENCE = new RegExp(`^(${NESTED})(`+"`{3,}|~{3,})(.*)$");
const MARKS = new RegExp(`^${NESTED}`);
const RULE = /^[ \t>]*(?:\|[ \t]*)?:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*\|?$/;
const isRule = (line) => /[|:]/.test(line) && !/[^|:\->\s]/.test(line) && RULE.test(line.trimEnd());
// The column a line's text starts in after `marks`, tabs stopping every 4.
const width = (marks) => { let n = 0; for (const c of marks) n += c === "\t" ? 4 - (n % 4) : 1; return n; };
// Where a table row splits into cells: its bare pipes, without the ones at its two ends.
function cellSplits(line) {
  const at = [];
  for (let i = 0; i < line.length; i++) { if (line[i] === "\\") i++; else if (line[i] === "|") at.push(i); }
  if (at.length && !line.slice(0, at[0]).replace(/>/g, "").trim()) at.shift();
  if (at.length && !line.slice(at.at(-1) + 1).trim()) at.pop();
  return at;
}
export function wholeText(text) {
  const all = text.replace(/\r\n?/g, "\n").split("\n");
  const end = all[0] === "---" ? all.indexOf("---", 1) : -1;
  if (end > 0) {
    const inner = all.slice(1, end), mark = fenceFor(inner);
    all.splice(0, end + 1, `${mark}yaml`, ...inner, mark, "");
  }
  // What the line is in: a code block, a table's columns, a list item's text column, an HTML block.
  let fence = null, columns = 0, item = 0, html = false;
  return all.map((line, i) => {
    const marks = MARKS.exec(line)[0], at = width(marks), listed = /[^\s>]/.test(marks), quoted = marks.includes(">");
    if (fence && line.trim() && (fence.quoted ? !/^\s*>/.test(line) : at < fence.inset && !quoted && !listed || (quoted || listed) && width(/^\s*/.exec(line)[0]) < fence.inset)) fence = null; // what held it ended
    if (fence) {
      const f = FENCE.exec(line);
      if (f && !listed && quoted === fence.quoted && at < fence.at + 4 && f[2][0] === fence.mark[0] && f[2].length >= fence.mark.length && !f[3].trim()) fence = null;
      return line;
    }
    const blank = !line.slice(marks.length).trim();
    if (blank) { columns = 0; html = false; if (!listed) return line; }
    if (listed) { item = at; columns = 0; }
    else if (quoted ? width(/^\s*/.exec(line)[0]) < item : at < item) item = quoted || at < 2 ? 0 : at;
    const f = FENCE.exec(line);
    // Indented further than its list item, it is no fence but code already.
    if (f && !(f[2][0] === "`" && f[3].includes("`")) && (listed || quoted || at < item + 4)) {
      fence = { mark: f[2], quoted, inset: quoted ? 0 : item, at: listed || quoted ? at : item };
      columns = 0;
      const apart = html; html = false;
      return apart ? `\n${line}` : line; // right under HTML it would be HTML too
    }
    if (/^ {0,3}<[a-z/!?]/i.test(line)) html = true;
    if (/^#{1,6}\s/.test(line.slice(marks.length))) columns = 0;
    if (isRule(line) && all[i - 1]?.includes("|")) { const n = cellSplits(line).length + 1; columns = columns ? Math.min(columns, n) : n; }
    else if (columns) {
      const extra = new Set(cellSplits(line).slice(columns - 1));
      if (extra.size) line = Array.from({ length: line.length }, (_, k) => (extra.has(k) ? "\\|" : line[k])).join("");
    }
    if (!listed && !quoted && at >= item + 4) return line; // code by its indent
    return line.replace(DEFINITION, "$1\\[").replace(MATH, (_all, before, run) => before + "\\$".repeat(run.length));
  }).join("\n");
}

// Whether a live terminal on this computer still names the item's folder (its `review_dir`
// label): only then does an answer reach anyone. As astrolabe-needs-you's reviewDirs.
export function isWaiting(list, dir) {
  return (Array.isArray(list) ? list : []).some((x) => x?.state === "live" && typeof x.address === "string" && !x.address.includes("/") && x.labels?.review_dir === dir);
}

// How long ago, for the strip.
const waited = (m) => !Number.isFinite(m) || m < 1 ? "just now" : m < 60 ? `${Math.floor(m)} min` : m < 2880 ? `${Math.floor(m / 60)} h` : `${Math.floor(m / 1440)} d`;

// The strip under the tabs, by the item's state (docs/fork/review-items.md § States; "gone": its
// folder is no longer there). `level` picks the color: wait (gold), sent (green), ended (gray).
// Null: no strip. `changes`: how many places differ from the plan read before, null when there is
// none, "many" when they are too long to compare. `choice` is what this pane sent, when it was this pane.
export function reviewStrip(state, { minutes = 0, changes = null, notes = 0, choice = null } = {}) {
  const many = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
  const sent = { approve: "Approved", feedback: "Feedback sent", resume: "Resumed" }[choice] ?? "Answered";
  switch (state) {
    case "open": return changes !== null
      ? { level: "wait", title: "Revised plan", detail: `${changes === "many" ? "too long to compare" : `${changes ? many(changes, "change") : "nothing changed"} since you read it`} · ${waited(minutes)}` }
      : { level: "wait", title: "Waiting for your answer", detail: waited(minutes) };
    case "answered": return { level: "sent", title: notes ? `${sent} · ${many(notes, "note")}` : sent, detail: "Claude hasn't picked it up yet." };
    case "delivered": return { level: "sent", title: notes ? `${sent} · ${many(notes, "note")}` : sent, detail: "Claude has it." };
    case "superseded": return { level: "wait", title: "The file changed", detail: "This isn't the text Claude asked about, so it can't be answered. Claude has to raise it again." };
    case "orphaned": return { level: "ended", title: "Claude's session ended", detail: "Nothing can be sent." };
    case "expired": return { level: "ended", title: "Claude stopped waiting", detail: "To act on it, ask Claude in its terminal." };
    case "closed": return { level: "ended", title: "Cleared from Needs you", detail: null };
    case "gone": return { level: "ended", title: "No longer waiting", detail: "Claude took it back or raised a new one." };
    case "stuck": case "refused": return { level: "ended", title: "This can't take an answer", detail: "Claude has to raise it again." };
    default: return null;
  }
}

// Only an open item takes an answer.
export const canAnswer = (state) => state === "open";

// Characters that draw as nothing or change how the text around them reads: the app's `hidden`
// list (src/fork/review.rs: keep the two in step), keeping line breaks and tabs in a note. The person never saw them,
// so they don't go back to Claude as the person's words.
const HIDDEN = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u2028-\u202e\u2060-\u206f\u2800\u3164\ufe00-\ufe0f\ufeff\uffa0\ufff9-\ufffb\u{13430}-\u{1343f}\u{1bca0}-\u{1bca3}\u{1d173}-\u{1d17a}\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/gu;
export const visible = (s) => s.replace(/\r\n?/g, "\n").replace(HIDDEN, "");
// Cut by characters, never inside a surrogate pair: the app can't draw half of one. Only as much
// of `s` is split up as n characters can take.
export const cut = (s, n) => { const c = Array.from(s.slice(0, 2 * n + 2)); return c.length > n ? c.slice(0, n).join("").trimEnd() : s; };
// The app refuses an answer over 64 KiB; notes stop short of that, leaving room for the stamp.
export const ANSWER_BYTES = 60000;
// UTF-8 bytes in a string, counted by hand: the app's script engine has no TextEncoder.
export function byteLength(s) {
  let n = 0;
  for (const c of s) { const p = c.codePointAt(0); n += p < 0x80 ? 1 : p < 0x800 ? 2 : p < 0x10000 ? 3 : 4; }
  return n;
}
const bytes = (v) => byteLength(JSON.stringify(v));

// The fields of an answer (the app adds v, run, sha and the time). Notes lose hidden characters
// and are cut to the bridge's limits; notes with no text are dropped, and so are the last ones
// once the answer would pass ANSWER_BYTES. With none left, approve_notes is a plain approve.
// Feedback without notes is allowed: it tells Claude to keep planning.
export function answerFields(choice, notes = []) {
  const kept = [];
  for (const n of Array.isArray(notes) ? notes : []) {
    if (kept.length >= NOTES_MAX) break;
    if (!n || typeof n !== "object") continue;
    const text = typeof n.text === "string" ? cut(visible(n.text).trim(), NOTE_MAX) : "";
    if (!text) continue;
    const words = typeof n.quote === "string" ? visible(n.quote).replace(/\s+/g, " ").trim() : "";
    const quote = Array.from(words).length > QUOTE_MAX ? `${cut(words, QUOTE_MAX - 1)}…` : words; // says it was cut
    const note = quote ? { quote, text } : { text };
    if (bytes([...kept, note]) > ANSWER_BYTES) break;
    kept.push(note);
  }
  if (choice === "approve") return { choice: "approve" };
  if (choice === "approve_notes") return kept.length ? { choice: "approve_notes", notes: kept } : { choice: "approve" };
  if (choice === "feedback") return kept.length ? { choice: "feedback", notes: kept } : { choice: "feedback" };
  return null;
}

// Whether each old note's quote still reads in the new text. The quote is what the pane drew and
// the text is markdown, so marks that don't draw (emphasis, code ticks, link targets, table bars,
// escapes, a line's list or quote mark) are ignored on both sides, and so is spacing.
const ENTITY = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": "\"", "&nbsp;": " " };
const squash = (s) => visible(s).split("\n").filter((l) => !isRule(l)).join("\n").replace(/\]\([^)\n]{0,2000}\)/g, "]").replace(/^[ \t>]*(?:(?:[-*+]|\d+[.)]|#{1,6})[ \t]+)?/gm, "")
  .replace(/&(?:amp|lt|gt|quot|nbsp);/g, (e) => ENTITY[e]).replace(/[`*_~=[\]\\|]/g, " ").replace(/\s+/g, "").toLowerCase();
export function noteFates(notes, text) {
  const now = squash(text ?? "");
  return notes.map((n) => {
    const quote = typeof n?.quote === "string" ? squash(n.quote) : "";
    return !quote ? "general" : now.includes(quote) ? "still there" : "changed";
  });
}
export const noteFate = (note, text) => noteFates([note], text)[0];

// Line changes from `before` to `after` (trailing spaces ignored; indentation counts, since in
// markdown it moves a step or makes code). Returns one mark per line of `after`: "same", "changed"
// (paired with a line removed at that spot) or "added" (past the lines removed there);
// side-by-side rows for the Changes view; and `changes`, the number of places that differ (a place
// where only blank lines moved doesn't count). A final newline is no line.
//
// Lines that are there once on both sides, in the same order, hold still; the stretches between
// them are compared by longest common subsequence. Past LINES_MAX lines on either side, or
// PAIRS_MAX pairs of lines to weigh in those stretches, it marks nothing (`tooBig`), so the caller
// says the plan is too long to compare: the app stops a mod's step after 500 ms.
export const LINES_MAX = 2000;
export const PAIRS_MAX = 750000;
const lines = (s) => { const l = typeof s === "string" && s ? s.split(/\r\n?|\n/) : []; if (l.at(-1) === "") l.pop(); return l; };

// Where each line that is there once in both `a` and `b` stands, as [i, j] pairs rising on both
// sides: the longest such run.
function anchors(a, b) {
  const once = (list) => { const at = new Map(); list.forEach((x, i) => at.set(x, at.has(x) ? -1 : i)); return at; };
  const inA = once(a), inB = once(b), ends = []; // ends[k]: the pair that closes the best run of k + 1
  a.forEach((x, i) => {
    const j = inA.get(x) === i ? inB.get(x) ?? -1 : -1;
    if (j < 0) return;
    let lo = 0, hi = ends.length;
    while (lo < hi) { const mid = (lo + hi) >> 1; if (ends[mid].j < j) lo = mid + 1; else hi = mid; }
    ends[lo] = { i, j, prev: ends[lo - 1] ?? null };
  });
  const out = [];
  for (let p = ends.at(-1) ?? null; p; p = p.prev) out.push([p.i, p.j]);
  return out.reverse();
}

export function lineChanges(before, after) {
  const a = lines(before), b = lines(after);
  const tooBig = () => ({ marks: b.map(() => "same"), rows: [], changes: 0, tooBig: true });
  if (a.length > LINES_MAX || b.length > LINES_MAX) return tooBig();
  const ka = a.map((x) => x.trimEnd()), kb = b.map((x) => x.trimEnd());
  const rows = [], marks = new Array(b.length).fill("same");
  let i = 0, j = 0, changes = 0, pairs = 0;
  for (const [toI, toJ] of [...anchors(ka, kb), [a.length, b.length]]) {
    // The same head and tail cost nothing: only the middle gets the table.
    const same = () => rows.push({ kind: "same", before: a[i++], after: b[j++] });
    while (i < toI && j < toJ && ka[i] === kb[j]) same();
    let n = toI, m = toJ;
    while (n > i && m > j && ka[n - 1] === kb[m - 1]) { n--; m--; }
    const top = i, left = j, here = new Set(kb.slice(j, m));
    let L = () => 0; // the common length of a[i..n) and b[j..m); none when they share no line
    if (ka.slice(i, n).some((x) => here.has(x))) {
      pairs += (n - i) * (m - j);
      if (pairs > PAIRS_MAX) return tooBig();
      const lcs = Array.from({ length: n - top + 1 }, () => new Uint16Array(m - left + 1));
      for (let y = n - top - 1; y >= 0; y--) for (let x = m - left - 1; x >= 0; x--)
        lcs[y][x] = ka[top + y] === kb[left + x] ? lcs[y + 1][x + 1] + 1 : Math.max(lcs[y + 1][x], lcs[y][x + 1]);
      L = (y, x) => lcs[y - top][x - left];
    }
    while (i < n || j < m) {
      if (i < n && j < m && ka[i] === kb[j]) { same(); continue; }
      // The lines removed and added before the next common one, paired in order.
      const del = [], add = [];
      while (i < n && (j >= m || L(i + 1, j) >= L(i, j + 1)) && !(j < m && ka[i] === kb[j])) del.push(a[i++]);
      while (j < m && (i >= n || L(i, j + 1) > L(i + 1, j)) && !(i < n && ka[i] === kb[j])) { marks[j] = add.length < del.length ? "changed" : "added"; add.push(b[j++]); }
      if (![...del, ...add].every((l) => !l.trim())) changes++;
      for (let k = 0; k < Math.max(del.length, add.length); k++)
        rows.push({ kind: k < del.length && k < add.length ? "changed" : k < del.length ? "removed" : "added", before: del[k] ?? null, after: add[k] ?? null });
    }
    while (i < toI) same(); // the same tail
    if (i < a.length && j < b.length) same(); // the anchor itself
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
