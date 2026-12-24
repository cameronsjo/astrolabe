// FORK(astrolabe-doc): the zoom levels: a doc's markdown with fewer of its own sentences. Nothing
// is reworded: every level only leaves text out, and each cut leaves a link that opens it again.
// Pure: no herdr import, so every rule here is tested in bun without a host.
//
//   1 Full     the text as it is (never folded)
//   2 Brief    two sentences a paragraph or list item, one a table cell
//   3 Points   one sentence a paragraph or list item, one a table cell; long code folds to a link
//   4 Outline  the headings, and one sentence (or a table's first two columns) under each
//
// Text this file can't cut with certainty (raw HTML, math, a paragraph with hard line breaks,
// unbalanced markup) stays whole.

export const LEVELS = Object.freeze(["Full", "Brief", "Points", "Outline"]);
export const SAYS = Object.freeze(["every word", "two sentences a paragraph", "one sentence a paragraph", "one sentence a section"]);

// A cut's link: the block it opens, by number. Its label sits between two word joiners, which don't
// draw, so a quote or a copy of folded text can leave the label out (`withoutFolds`).
export const FOLD = "astrolabe-fold:";
const J = "\u2060";
const link = (label, id) => `[${J}${label}${J}](<${FOLD}${id}>)`;
export function foldTarget(url) {
  const m = typeof url === "string" && url.startsWith(FOLD) ? /^\d{1,7}$/.exec(url.slice(FOLD.length)) : null;
  return m ? Number(m[0]) : null;
}
// Folded text without the cuts' links: markdown as `fold` wrote it, or words picked from the drawing.
export const withoutFolds = (text) => text.replace(/(?<![ \n])[ \n]*\[\u2060[^\u2060\n]*\u2060\]\(<astrolabe-fold:\d+>\)/g, "").replace(/\s?\u2060(?:\+\d+(?: lines of code)?|close|whole table)\u2060/g, "");

const LONG = 20000; // characters: a longer paragraph stays whole, so one odd line can't stall the pane
const LONG_CODE = 8; // lines: Points folds a longer block of code
const ABBREVIATION = /(?:^|[\s(])(?:e\.g|i\.e|etc|vs|cf|al|approx|Dr|Mr|Mrs|Ms|St|Fig|Eq|No|[A-Z])\.$/;

// Where the sentences of a paragraph end, as offsets into it. The last is always the paragraph's
// end. A stop inside a code span, a link, brackets or open emphasis is not an end, so markup is
// never cut in half; markup left open means no later end is found and the rest stays together.
export function sentenceEnds(text) {
  const ends = [];
  if (text.length > LONG) return [text.length];
  const mark = /\\.|`+|\*+|<\/?[A-Za-z][^<>\n]{0,500}>|<[a-z][a-z0-9+.-]*:[^<>\s]{0,1000}>|\]\([^()\s]{0,2000}(?:\([^()\s]{0,500}\)[^()\s]{0,500})?(?:\s+"[^"\n]{0,500}")?\)|\]\(<[^<>\n]{0,400}>\)|[[\]()]|[.!?]+|[。！？]/g;
  const closed = new Map(); // run length: no closing run of it after here
  let depth = 0, strong = false, emphasis = false, tag = 0;
  for (let m; (m = mark.exec(text));) {
    const s = m[0], c = s[0], at = m.index;
    if (c === "\\") continue;
    if (c === "`") {
      if (closed.has(s.length)) continue;
      const run = new RegExp("(?<!`)`{" + s.length + "}(?!`)", "g");
      run.lastIndex = at + s.length;
      const close = run.exec(text);
      if (close) mark.lastIndex = close.index + s.length; else closed.set(s.length, true);
    } else if (c === "*") {
      if (/\s/.test(text[at - 1] ?? " ") && /\s/.test(text[at + s.length] ?? " ")) continue; // a loose star
      if (s.length >= 2) strong = !strong;
      if (s.length % 2) emphasis = !emphasis;
    } else if (c === "<") {
      if (/^<\w+:/.test(s) || /^<(?:br|img|hr|input|wbr)\b/i.test(s) || s.endsWith("/>")) continue;
      tag = Math.max(0, tag + (s[1] === "/" ? -1 : 1));
    } else if (c === "[" || c === "(") depth++;
    else if (c === "]" || c === ")") depth = Math.max(0, depth - 1);
    else {
      // The closers right after the stop belong to its sentence.
      const wide = c > "\u007f";
      const tail = /^(?:\*+|<\/\w+>|["'”’)\]_])*/.exec(text.slice(at + s.length, at + s.length + 60))[0];
      const end = at + s.length + tail.length, next = text.slice(end, end + 40);
      if (end >= text.length || !(wide || /^\s/.test(next))) continue;
      const stars = (tail.match(/\*+/g) ?? []).reduce((n, r) => n + r.length, 0);
      const open = (strong ? 2 : 0) + (emphasis ? 1 : 0);
      const shut = (tail.match(/[)\]]/g) ?? []).length, untag = (tail.match(/<\//g) ?? []).length;
      if (stars !== open || shut !== depth || untag !== tag) continue;
      if (s === "." && ABBREVIATION.test(text.slice(Math.max(0, at - 12), at + 1))) continue;
      if (s.length > 1 && s[0] === "." && /^\s+[a-z]/.test(next)) continue; // "wait... then"
      ends.push(end);
      strong = emphasis = false; depth = tag = 0;
      mark.lastIndex = end;
    }
  }
  if (ends.at(-1) !== text.trimEnd().length) ends.push(text.trimEnd().length);
  return ends;
}

const FENCE = /^(\s*)(`{3,}|~{3,})/;
const ITEM = /^(\s*(?:[-*+]|\d{1,9}[.)])\s+(?:\[[ xX]\]\s+)?)(\S.*)$/;
const HEADING = /^\s{0,3}#{1,6}(?:\s|$)/;
const RULE = /^\s{0,3}(?:(?:\*\s*){3,}|(?:-\s*){3,}|(?:_\s*){3,})$/;
const DELIMITER = /^\s*\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?\s*$/;
const indent = (line) => line.length - line.trimStart().length;
const isTable = (lines, i) => lines[i].includes("|") && (lines[i + 1] ?? "").includes("|") && DELIMITER.test(lines[i + 1]);

// The markdown as blocks, in order: { kind, lines, start } with `start` its offset in the text.
// A list item's own paragraph is a "text" block of its own, `lead` the marker before it; `gap` is
// whether a blank line came before.
function blocksOf(markdown) {
  const lines = markdown.split("\n"), out = [];
  let i = 0, offset = 0, gap = false, content = -1; // content: where the last list item's text starts
  const add = (kind, count, more = {}) => {
    const took = lines.slice(i, i + count);
    out.push({ kind, lines: took, start: offset, gap, ...more });
    for (const line of took) offset += line.length + 1;
    i += count; gap = false;
  };
  const span = (stop) => { let n = 1; while (i + n < lines.length && !stop(lines[i + n], i + n)) n++; return n; };
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) { gap = true; offset += line.length + 1; i++; continue; }
    const fence = FENCE.exec(line);
    if (fence) {
      const close = new RegExp(`^\\s*\\${fence[2][0]}{${fence[2].length},}\\s*$`);
      let n = 1; while (i + n < lines.length && !close.test(lines[i + n])) n++;
      add("code", Math.min(n + 1, lines.length - i)); continue;
    }
    const item = RULE.test(line) ? null : ITEM.exec(line);
    if (!item && indent(line) === 0) content = -1;
    // Four spaces in from the text around it is code, which keeps its lines.
    if (!item && gap && indent(line) >= Math.max(content, 0) + 4) { add("whole", span((l) => !l.trim())); continue; }
    if (HEADING.test(line)) { add("heading", 1); continue; }
    if (RULE.test(line)) { add("rule", 1); continue; }
    if (!item && isTable(lines, i)) { add("table", span((l) => !l.trim() || !l.includes("|"))); continue; }
    if (/^\s*>/.test(line)) { add("quote", span((l) => !/^\s*>/.test(l))); continue; }
    if (/^\s*(?:<[A-Za-z!/?]|\$\$|\[[^\]]+\]:\s)/.test(line) && !/^\s*<(?:mark|b|i|em|strong|code|kbd|a|sub|sup|https?:)\b/i.test(line)) { add("whole", span((l) => !l.trim() || HEADING.test(l))); continue; }
    if (item) content = item[1].length;
    const n = span((l, at) => !l.trim() || FENCE.test(l) || HEADING.test(l) || /^\s*>/.test(l) || ITEM.test(l) || isTable(lines, at) || RULE.test(l) && !/^\s*-+\s*$/.test(l));
    const last = lines[i + n - 1];
    if (n > 1 && /^\s{0,3}(?:=+|-+)\s*$/.test(last)) { add("heading", n); continue; } // underlined
    const image = !item && lines.slice(i, i + n).every((l) => /^\s*!\[[^\]]{0,500}\]\(/.test(l) && l.trimEnd().endsWith(")"));
    add(image ? "image" : "text", n, { lead: item ? item[1] : /^\s*/.exec(line)[0], item: Boolean(item) });
  }
  return out;
}

const countWords = (text) => (text.replace(/\]\([^)\s]{0,400}\)/g, "]").match(/[^\s|]*[^\s|#>*`~+=:-][^\s|]*/g) ?? []).length;

// Cells of a table row, as written. Only an escaped pipe doesn't end one.
function cells(row) {
  const parts = row.trim().replace(/^\|/, "").replace(/(?<!\\)\|$/, "").split(/(?<!\\)\|/);
  return parts.map((c) => c.trim());
}

// The key an opened block is remembered by: its words, so it stays open when the file changes
// elsewhere.
const keyOf = (block) => block.lines.join("\n");

// The doc at `level`, with the blocks whose keys are in `opened` whole. Gives the text to draw;
// `keys` by link number; `spots`, where each kept block starts in the doc (`from`) and in the text
// (`at`); and the words shown and in all.
export function fold(markdown, level, opened = new Set()) {
  const keys = [], spots = [], blocks = blocksOf(markdown);
  if (level === 4 && !blocks.some((b) => b.kind === "heading")) level = 3; // no sections to outline
  const out = { text: "" };
  let first = true; // Outline: nothing kept yet under this heading
  let apart = false; // a cut's link closed the last block: what follows must not run into it
  const put = (block, text) => {
    out.text += !out.text ? "" : block.gap || apart || level === 4 ? "\n\n" : "\n";
    apart = false;
    spots.push({ from: block.start, at: out.text.length });
    out.text += text;
  };
  const cut = (block, label) => { keys.push(keyOf(block)); return link(label, keys.length - 1); };
  // A paragraph's or item's first sentences, with how many more there are. Lines after the first
  // keep their indent, so an item stays an item.
  const sentences = (block, keep, open) => {
    const whole = block.lines.join("\n"), body = whole.slice(block.lead.length);
    if (block.lines.some((l, i) => i < block.lines.length - 1 && /(?: {2}|\\)$/.test(l))) return whole;
    const ends = sentenceEnds(body);
    if (ends.length <= keep) return whole;
    if (open) return `${whole.trimEnd()} ${cut(block, "close")}`;
    return `${block.lead}${body.slice(0, ends[keep - 1])} ${cut(block, `+${ends.length - keep}`)}`;
  };
  const table = (block, open) => {
    if (open) return `${block.lines.join("\n")}\n\n${cut(block, "close")}`;
    const rows = block.lines.map(cells), columns = level === 4 ? 2 : Infinity;
    let less = rows[0].length > columns;
    const drawn = rows.map((row, r) => `| ${row.slice(0, columns).map((cell) => {
      if (r < 2) return cell;
      const end = sentenceEnds(cell)[0];
      if (end < cell.length) less = true;
      return cell.slice(0, end);
    }).join(" | ")} |`);
    return less ? `${drawn.join("\n")}\n\n${cut(block, "whole table")}` : block.lines.join("\n");
  };
  for (const block of blocks) {
    const { kind } = block, whole = block.lines.join("\n"), open = opened.has(keyOf(block)), had = keys.length;
    if (kind === "heading") { put(block, whole); first = true; continue; }
    if (level === 4 && !open && !(first && (kind === "text" || kind === "table" || kind === "quote"))) continue;
    if (kind === "text") put(block, sentences(block, level === 2 ? 2 : 1, open));
    else if (kind === "table") put(block, table(block, open));
    else if (kind === "code" && level >= 3 && block.lines.length - 2 > LONG_CODE) {
      const pad = /^\s*/.exec(block.lines[0])[0];
      put({ ...block, gap: true }, open ? `${whole}\n\n${pad}${cut(block, "close")}` : `${pad}${cut(block, `+${block.lines.length - 2} lines of code`)}`);
    } else if (kind === "quote") {
      // The words inside, folded the same way, each line quoted again. Its cuts open the whole quote.
      const inner = open ? null : fold(block.lines.map((l) => l.replace(/^\s*>\s?/, "")).join("\n"), Math.min(level, 3));
      const pad = /^\s*/.exec(block.lines[0])[0];
      if (open) put(block, `${whole}\n${pad}>\n${pad}> ${cut(block, "close")}`);
      else put(block, inner.keys.length ? inner.text.replace(/\(<astrolabe-fold:\d+>\)/g, () => /\(.*\)/.exec(cut(block, "+"))[0]).split("\n").map((l) => `${pad}> ${l}`.trimEnd()).join("\n") : whole);
    } else put(block, whole);
    apart = keys.length > had && kind !== "text";
    first = false;
  }
  return { text: out.text, keys, spots, shown: countWords(withoutFolds(out.text)), total: countWords(markdown) };
}

// The place in one text of a doc that shows what `offset` shows in another: `before` and `after`
// are their `fold` results, null for the full text. The block that starts at or before it, or the nearest
// one above that is still shown. Null for the start of the doc.
export function samePlace(before, after, offset) {
  const last = (spots, by, to) => { let hit = null; for (const s of spots) { if (s[by] > to) break; hit = s; } return hit; };
  const from = before ? last(before.spots, "at", offset)?.from ?? 0 : offset;
  if (!after) return from || null;
  return last(after.spots, "from", from)?.at || null;
}

// How long the words take to read, at 230 a minute.
export function readingTime(words) {
  const seconds = words / 230 * 60;
  return seconds < 50 ? `${Math.max(5, Math.ceil(seconds / 5) * 5)} s` : `${Math.max(1, Math.round(seconds / 60))} min`;
}
