// FORK(astrolabe-doc): the zoom levels: a doc's markdown with fewer of its own sentences. Nothing
// is reworded: every level only leaves text out, and each cut leaves a link that opens it again.
// Pure: no herdr import, so every rule here is tested in bun without a host.
//
//   1 Full     the text as it is (never folded)
//   2 Brief    two sentences a paragraph or list item, one a table cell
//   3 Points   one sentence a paragraph or list item, one a table cell; long code, and what is
//              nested in a list item, fold to a link
//   4 Outline  the headings, with one sentence (or a table's first two columns) under each and a
//              link that opens the rest of the section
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
const WORDS = "\\+\\d+(?: words?| lines of code)?|more|close|whole table";
const LABEL = `\\u2060(?:${WORDS})\\u2060`, LIKE_LABEL = new RegExp(`^(?:${WORDS})$`);
const OWN = new RegExp(`\\[\\u2060([^\\u2060]{1,30})\\u2060\\]\\(<${FOLD}\\d+>\\)`, "g");
const LINKS = new RegExp(`(?<![ \\n])[ \\n]*\\[${LABEL}\\]\\(<${FOLD}\\d+>\\)`, "g"), LABELS = new RegExp(`\\s?${LABEL}`, "g");
const OPEN = "**\u2060", SHUT = "\u2060**", BOLD = /\*\*\u2060|\u2060\*\*/g; // around a phrase `fold` made bold; a pick may hold one end
export const withoutFolds = (text) => text.replace(LINKS, "").replace(LABELS, "").replace(BOLD, "");

const LONG = 20000; // characters: a longer paragraph stays whole, so one odd line can't stall the pane
const LONG_CODE = 8; // lines: Points folds a longer block of code
const ABBREVIATION = /(?:^|[\s(])(?:e\.g|i\.e|etc|vs|cf|al|approx|Dr|Mr|Mrs|Ms|St|Fig|Eq|No|[A-Z])\.$/;

// Where the sentences of a paragraph end, as offsets into it. The last is always the paragraph's
// end. A stop inside a code span, math, a comment, a link, brackets or open emphasis is not an end,
// so markup is never cut in half; markup left open means no later end is found and the rest stays
// together.
const MARK = new RegExp([
  /\\./, /`+/, /<!--/, /<\/?[A-Za-z][^<>\n]{0,500}>/, /<[a-z][a-z0-9+.-]*:[^<>\s]{0,1000}>/,
  /\$\$[^$]{1,300}\$\$/, /\$(?=\S)[^$\n]{0,300}\$(?!\d)/, /\*+/, /_+/, /~~/,
  /\]\(<[^<>\n]{0,400}>\)/, /\]\([^()\s]{0,400}(?:\([^()\s]{0,100}\)[^()\s]{0,100})?(?:\s+"[^"\n]{0,200}")?\)/,
  /[[\]()]/, /[.!?]+|[。！？]/,
].map((r) => r.source).join("|"), "g");
const CLOSERS = /^(?:\*+|_+|~~|<\/\w+>|["'”’)\]])*/;
const WORD = /[\p{L}\p{N}]/u;
// What is open: emphasis by its mark, brackets and tags by count.
const opens = () => ({ "**": 0, "*": 0, "__": 0, "_": 0, "~~": 0, depth: 0, tag: 0 });
function mark(state, run) {
  const c = run[0];
  if (run === "~~") state["~~"] ^= 1;
  else { if (run.length >= 2) state[c + c] ^= 1; if (run.length % 2) state[c] ^= 1; }
}
export function sentenceEnds(text) {
  const ends = [], length = text.trimEnd().length;
  if (text.length > LONG) return [length];
  const find = new RegExp(MARK.source, "g");
  const closed = new Set(); // lengths of backtick runs that no later run closes
  let open = opens();
  for (let m; (m = find.exec(text));) {
    const s = m[0], c = s[0], at = m.index;
    if (c === "\\") continue;
    if (c === "$") { if (s.length > 2 && /\s/.test(s.at(-2))) find.lastIndex = at + 1; continue; } // math is skipped; a price isn't math
    if (s === "<!--") {
      const end = text.indexOf("-->", at + 4);
      if (end < 0) break;
      find.lastIndex = end + 3;
    } else if (c === "`") {
      if (closed.has(s.length)) continue;
      const run = new RegExp("(?<!`)`{" + s.length + "}(?!`)", "g");
      run.lastIndex = at + s.length;
      const close = run.exec(text);
      if (close) find.lastIndex = close.index + s.length; else closed.add(s.length);
    } else if (c === "*" || c === "_" || c === "~") {
      const before = text[at - 1] ?? " ", after = text[at + s.length] ?? " ";
      if (/\s/.test(before) && /\s/.test(after)) continue; // a loose star
      if (c === "_" && WORD.test(before) && WORD.test(after)) continue; // snake_case
      mark(open, s);
    } else if (c === "<") {
      if (/^<\w+:/.test(s) || /^<(?:br|img|hr|input|wbr)\b/i.test(s) || s.endsWith("/>")) continue;
      open.tag = Math.max(0, open.tag + (s[1] === "/" ? -1 : 1));
    } else if (c === "[" || c === "(") open.depth++;
    else if (c === "]" || c === ")") open.depth = Math.max(0, open.depth - 1);
    else {
      // The closers right after the stop belong to its sentence.
      const tail = CLOSERS.exec(text.slice(at + s.length, at + s.length + 60))[0];
      const end = at + s.length + tail.length, next = text.slice(end, end + 40);
      if (end >= length || !(c > "\u007f" || /^\s/.test(next))) continue;
      const after = { ...open };
      for (const [t] of tail.matchAll(/\*+|_+|~~|<\/|[)\]]/g)) {
        if (t === "</") after.tag--; else if (t === ")" || t === "]") after.depth--; else mark(after, t);
      }
      if (Object.values(after).some((n) => n !== 0)) continue;
      if (s === "." && ABBREVIATION.test(text.slice(Math.max(0, at - 12), at + 1))) continue;
      if (s.length > 1 && c === "." && /^\s+[a-z]/.test(next)) continue; // "wait... then"
      ends.push(end);
      open = opens();
      find.lastIndex = end;
    }
  }
  ends.push(length);
  return ends;
}

const FENCE = /^\s*(?:(`{3,})[^`]*$|(~{3,}))/;
const ITEM = /^(\s*(?:[-*+]|\d{1,9}[.)])\s+(?:\[[ xX]\]\s+)?)(\S.*)$/;
const HEADING = /^\s{0,3}#{1,6}(?:\s|$)/;
const RULE = /^\s{0,3}(?:(?:\*\s*){3,}|(?:-\s*){3,}|(?:_\s*){3,})$/;
const DEFINITION = /^\s{0,3}\[[^\]]{1,500}\]:\s/;
// Raw blocks that run to their own end, blank lines included: [how one starts, what ends it].
const RAW = [[/^\s*<!--/, /-->/g], [/^\s*<(?:pre|script|style|textarea)\b/i, /<\/(?:pre|script|style|textarea)>/gi], [/^\s*<\?/, /\?>/g], [/^\s*<![A-Za-z]/, />/g], [/^\s*<!\[CDATA\[/, /\]\]>/g], [/^\s*\$\$/, /\$\$/g]];
// Columns before a line's text; a tab counts as four.
const indent = (line) => /^\s*/.exec(line)[0].replaceAll("\t", "    ").length;
const UNDERLINE = /^\s{0,3}(?:=+|-+)\s*$/;
const isTable = (lines, i) => lines[i].includes("|") && (lines[i + 1] ?? "").includes("|") && cells(lines[i + 1]).every((c) => /^:?-+:?$/.test(c));

// The markdown as blocks, in order: { kind, lines, start } with `start` its offset in the text.
// A list item's own paragraph is a "text" block of its own, `lead` the marker before it; `gap` is
// whether a blank line came before.
function blocksOf(markdown) {
  const lines = markdown.split("\n"), out = [];
  let i = 0, offset = 0, gap = false, content = -1; // content: where the last list item's text starts
  const add = (kind, count, lead = "") => {
    const took = lines.slice(i, i + count);
    out.push({ kind, lines: took, start: offset, gap, lead });
    for (const line of took) offset += line.length + 1;
    i += count; gap = false;
  };
  const span = (stop) => { let n = 1; while (i + n < lines.length && !stop(lines[i + n], i + n)) n++; return n; };
  // The line a paragraph can't run on into.
  const breaks = (l, at) => !l.trim() || FENCE.test(l) || HEADING.test(l) || /^\s*>/.test(l) || ITEM.test(l) || RAW.some(([start]) => start.test(l)) || isTable(lines, at) || RULE.test(l) && !/^\s*-+\s*$/.test(l);
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) { gap = true; offset += line.length + 1; i++; continue; }
    const item = RULE.test(line) ? null : ITEM.exec(line);
    const lead = item ? item[1] : /^\s*/.exec(line)[0], body = item ? item[2] : line;
    if (!item && gap) content = lead === "" ? -1 : Math.min(content, indent(line)); // back out of an inner item
    // Four spaces in from the text around it is code, which keeps its lines.
    if ((gap || !["text", "quote", "definition"].includes(out.at(-1)?.kind)) && indent(line) >= Math.max(content, 0) + 4) { add("whole", span((l) => !l.trim())); continue; }
    const fence = FENCE.exec(body);
    if (fence) {
      const run = fence[1] ?? fence[2], close = new RegExp(`^\\s*\\${run[0]}{${run.length},}\\s*$`);
      if (item) content = lead.length;
      // It ends at its closing line, or before the first line that has left its list item.
      const inside = item ? /^\s*\S+\s+/.exec(line)[0].length : indent(line) >= content ? Math.max(content, 0) : 0;
      const left = (l) => l.trim() !== "" && indent(l) < inside;
      const n = span((l) => close.test(l) || left(l)), end = lines[i + n];
      add("code", end !== undefined && close.test(end) && !left(end) ? n + 1 : n, lead); continue;
    }
    const raw = RAW.find(([start]) => start.test(body));
    if (raw) {
      let n = 0, from = /^\s*(?:<!--|\$\$|<[?!]?\w*)/.exec(body)[0].length + line.length - body.length;
      for (; i + n < lines.length; n++, from = 0) { const end = new RegExp(raw[1].source, raw[1].flags); end.lastIndex = from; if (end.test(lines[i + n])) break; }
      // What follows the end on its line, and up to a blank one, stays with it.
      n = Math.min(n + 1, lines.length - i);
      while (i + n < lines.length && lines[i + n].trim() && !HEADING.test(lines[i + n])) n++;
      add("whole", n); continue;
    }
    if (HEADING.test(line)) { content = -1; add("heading", 1); continue; }
    if (RULE.test(line)) { add("rule", 1); continue; }
    if (!item && isTable(lines, i)) { add("table", span((l) => !l.trim() || !l.includes("|")), lead); continue; }
    // A quote holds the lines that run on from its last paragraph without their own mark.
    if (/^\s*>/.test(line)) {
      let fenced = false, runs = false; // inside code; the last line can be run on from
      const see = (l) => { const words = l.replace(/^[\s>]+/, ""), mark = FENCE.test(words); if (mark) fenced = !fenced; runs = !fenced && !mark && words !== "" && !HEADING.test(words); };
      see(line);
      add("quote", span((l, at) => { if (/^\s*>/.test(l)) { see(l); return false; } return !runs || breaks(l, at); }), lead); continue;
    }
    if (DEFINITION.test(line)) { add("definition", span((l) => !l.trim())); continue; }
    if (/^\s*<[A-Za-z!/?]/.test(body) && !/^\s*<(?:mark|b|i|em|strong|code|kbd|a|sub|sup|https?:)\b/i.test(body)) { add("whole", span((l) => !l.trim() || HEADING.test(l))); continue; }
    if (item) content = lead.length;
    if (item && HEADING.test(body)) { add("whole", 1, lead); continue; }
    // A line of dashes underlines the text above it as a heading, or ends a list item as a rule.
    let under = false;
    const n = span((l, at) => under || breaks(l, at) || (item ? RULE.test(l) && indent(l) < content : (under = UNDERLINE.test(l), false)));
    if (under) { add("heading", n); continue; }
    const image = !item && lines.slice(i, i + n).every((l) => /^\s*!\[[^\]]{0,500}\]\(/.test(l) && l.trimEnd().endsWith(")"));
    add(image ? "image" : "text", n, lead);
  }
  return out;
}

// Words, for "how much is shown": runs with a letter or digit in them, and each Chinese or Japanese
// character, which are written without spaces.
const WIDE = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/gu;
function countWords(text) {
  let n = 0;
  for (const run of text.replace(/\]\([^)\s[\]]{0,400}\)/g, "]").split(/[\s|]+/)) if (WORD.test(run)) n += run.match(WIDE)?.length ?? 1;
  return n;
}

// Cells of a table row, as written. Only an escaped pipe doesn't end one.
function cells(row) {
  const parts = row.trim().replace(/^\|/, "").replace(/(?<!\\)\|$/, "").split(/(?<!\\)\|/);
  return parts.map((c) => c.trim());
}

const HARD = /(?: {2}|\\)$/; // a line that ends in a hard break
const hard = (block) => block.lines.some((l, i) => i < block.lines.length - 1 && HARD.test(l));
export const wordCount = (text) => countWords(text);
const bodyOf = (block) => block.lines.join("\n").slice(block.lead.length);
const unquoted = (block) => block.lines.map((l) => l.replace(/^\s*>\s?/, "")).join("\n");

// The running words of a doc, in order: each heading, quote, and paragraph or item as { kind, start, text }.
export const prose = (markdown) => blocksOf(markdown).filter(({ kind }) => kind === "text" || kind === "heading" || kind === "quote")
  .map((block) => ({ kind: block.kind, start: block.start + block.lead.length, text: bodyOf(block) }));

// The column a list item's own text starts at, where markdown looks for what is nested in it. A task's box is part of
// that text, and so is all but one of five spaces or more.
function columnOf(lead) {
  const [, space, mark, after] = /^(\s*)(\S+)(\s*)/.exec(lead), end = indent(space) + mark.length;
  let to = end;
  for (const c of after) to += c === "\t" ? 4 - to % 4 : 1;
  return to - end > 4 ? end + 1 : to;
}
// A line that is more than words in a list item: a quote, a tag, a table, a link's address, another list mark, a fence,
// math, a rule or a heading's underline, or a task box with nothing after it.
const MORE = /^(?:[>|<]|\[.*\]:|(?:[-*+]|\d{1,9}[.)])(?:\s|$)|```|~~~|\$\$|\[[ xX]\]\s*$|[\s|:=*_-]+$)/;
// Notes where each block starts (`at`, its column) and marks (`runs`) each numbered line that is really text of what stands above it: a number other than 1 starts an item
// only in a list of the same numbers already going, after a blank line, or after something that isn't text.
function markRuns(blocks) {
  const lists = []; // the lists going, outermost first
  blocks.forEach((block, i) => {
    const at = block.at = indent(block.lines[0]), item = block.kind === "text" && block.lead.trim(), number = /^(\d+)([.)])/.exec(item);
    while (lists.length && (item ? lists.at(-1).at > at : lists.at(-1).at >= at)) lists.pop();
    const going = lists.at(-1)?.at === at && lists.at(-1).mark === number?.[2];
    block.runs = Boolean(number) && Number(number[1]) !== 1 && !going && !block.gap && i > 0 && !["heading", "code", "rule"].includes(blocks[i - 1].kind);
    if (!item || block.runs) return;
    if (lists.at(-1)?.at === at) lists.pop();
    lists.push({ at, mark: number?.[2] });
  });
}
const MOST = 200; // blocks one item folds; also bounds the time a doc of refusals takes
// Whether a block's words end with it: no tag or code runs on out of it.
function closed(body) {
  const runs = body.match(/`+/g) ?? [];
  return body.lastIndexOf("<") <= body.lastIndexOf(">") && !body.includes("\\`") && runs.length % 2 === 0 && runs.every((r, k) => k % 2 === 0 || r.length === runs[k - 1].length);
}
// Whether all of a block is plain words.
const plain = (body) => closed(body) && !/^\[[^\]]*\]:/.test(body) && !body.split("\n").some((l) => MORE.test(l.trimStart()));
// The text nested in the list item at `i`: the items and paragraphs under it. None unless all of it is plain words
// that Points can leave out with nothing around them reading differently.
function inside(blocks, i) {
  const own = blocks[i].at, from = columnOf(blocks[i].lead);
  if (/^\s*\S+\s{5}/.test(blocks[i].lead)) return []; // code
  let n = i, column = from; // where the text of the item last seen starts
  do {
    const block = blocks[n], { at } = block;
    if (n - i > MOST || block.runs || block.kind !== "text" || n > i && at >= column + 4) return []; // the last is code
    block.plain ??= plain(bodyOf(block));
    if (!block.plain) return [];
    if (block.lead.trim()) column = columnOf(block.lead);
    n++;
  } while (n < blocks.length && blocks[n].at >= from);
  // What follows starts for itself: after a blank line, as a heading, or as an item no further in than this one.
  const next = blocks[n];
  if (next && !next.gap && !(HEADING.test(next.lines[0]) && next.at < 4) && (next.kind !== "text" || !next.lead.trim() || next.at > own || next.runs)) return [];
  // Four further in than the item above, or so far in after a plain paragraph, markdown may read an item as text or code.
  const before = blocks[i - 1];
  if (before?.kind === "text" && own - (before.lead.trim() ? columnOf(before.lead) : 0) >= 4) return [];
  return blocks.slice(i + 1, n);
}

// What there is to choose from, in order: each heading as { heading }, and each paragraph or item
// `fold` can cut as { key, sentences }, its text and that text in sentences.
export function paragraphs(markdown, depth = 0) {
  return blocksOf(markdown).flatMap((block) => {
    if (block.kind === "heading") return [{ heading: block.lines.join("\n") }];
    if (block.kind === "quote" && depth < 2) return paragraphs(unquoted(block), depth + 1).filter((p) => p.sentences);
    if (block.kind !== "text" || hard(block)) return [];
    const key = bodyOf(block);
    let from = 0;
    return [{ key, sentences: sentenceEnds(key).map((to) => { const s = key.slice(from, to); from = to; return s; }) }];
  });
}

// `text` with `phrases` bold, where a phrase stands in plain words: never inside code, a link, an
// address, math, an entity or a tag, and not at all in text with emphasis of its own. Joiners inside
// the marks tell ours from the doc's, so neither a phrase nor the text between two may read as
// a cut's label.
const MARKUP = /\\.|(?<!`)(`+)(?!`)[^]{1,400}?(?<!`)\1(?!`)|!?\[(?:[^[\]]|\[[^[\]]{0,200}\]){0,400}\](?:\((?:[^()]|\([^()]{0,200}\)){0,400}\)|\[[^\]]{0,400}\])?|<[^>]{0,400}>|\$[^$]{0,400}\$|(?:https?:\/\/|www\.)\S{0,2000}|&#?\w{1,40};|(?<![\w.+-])[\w.+-]{1,64}@[\w.-]{1,255}/gi;
const EMPHASIS = /[*`]|~~|\]\(|(?<![\p{L}\p{N}])_|_(?![\p{L}\p{N}])/u;
const EDGE = /[\p{L}\p{N}]/u, UNSPACED = new RegExp(WIDE.source, "u");
function embolden(text, phrases) {
  if (text.length > LONG) return text;
  const plain = text.replace(MARKUP, (m) => "\0".repeat(m.length)), at = [];
  if (EMPHASIS.test(plain)) return text;
  const runsOn = (a, b) => EDGE.test(a ?? " ") && !UNSPACED.test(a) && !UNSPACED.test(b); // the phrase is part of a longer word
  for (const phrase of phrases) {
    const i = plain.indexOf(phrase), end = i + phrase.length;
    if (i < 0 || LIKE_LABEL.test(phrase) || !EDGE.test(phrase[0]) || !EDGE.test(phrase.at(-1)) || /[[\]<>$\\\0\n]/.test(phrase)) continue;
    if (runsOn(plain[i - 1], phrase[0]) || runsOn(plain[end], phrase.at(-1)) || at.some(([a, b]) => (i < b && a < end) || LIKE_LABEL.test(plain.slice(b, i)) || LIKE_LABEL.test(plain.slice(end, a)))) continue;
    at.push([i, end]);
  }
  for (const [a, b] of at.sort((x, y) => y[0] - x[0])) text = `${text.slice(0, a)}${OPEN}${text.slice(a, b)}${SHUT}${text.slice(b)}`;
  return text;
}

// The sentences of `body` at `kept`, in its order. A sentence that would open a list, a comment or
// the like at the start of the paragraph gives null, and a joiner keeps two that weren't neighbours
// from making markup between them (`!` and `[x](y)`). Two with a space between need none, and one
// there would stop the first from closing its own bold; so would one after bold with no space, which gets a space.
const OPENS = /^(?:(?:[-*+]|\d{1,9}[.)])(?:\s|$)|<|\[(?:[ xX]\]|!|[^]*?\]:))/; // a bare list mark, a tag, a task box, a callout, a link's definition
function choose(body, ends, kept) {
  let text = "";
  kept.forEach((k, n) => {
    const next = body.slice(ends[k - 1] ?? 0, ends[k]);
    text += n && k !== kept[n - 1] + 1 && /\S$/.test(text) && /^\S/.test(next) ? `${/[*_~]$/.test(text) ? " " : "\u2060"}${next}` : next;
  });
  text = text.trimStart();
  const blocks = blocksOf(text);
  return blocks.length === 1 && blocks[0].kind === "text" && !blocks[0].lead && !OPENS.test(text) ? text : null;
}

// The doc at `level` (2 to 4), with the blocks whose keys are in `opened` whole. Gives the text to
// draw; `keys` by link number; `spots`, where each kept block starts in the doc (`from`) and in the
// text (`at`), and `upto` of it; the words shown and in all; and the `level` drawn, Points where
// there is no heading to outline. `picks` (picks.js) says which sentences to keep and which phrases
// to make bold; a paragraph without one keeps its first. `depth` is how many quotes this text is
// inside; `bare` leaves the cuts' links out.
export function fold(markdown, level, opened = new Set(), picks = null, depth = 0, bare = false) {
  const keys = [], spots = [], blocks = blocksOf(markdown);
  if (level === 4 && !blocks.some((b) => b.kind === "heading")) level = 3; // no sections to outline
  if (level === 3) markRuns(blocks);
  let text = "", apart = false; // apart: a cut's link closed the last block, so the next can't run on from it
  const put = (block, drawn, upto = Infinity) => {
    text += !text ? "" : block.gap || apart || level === 4 ? "\n\n" : "\n";
    apart = false;
    spots.push({ from: block.start, at: text.length, upto });
    text += drawn;
  };
  const cut = (key, label) => { keys.push(key); return bare ? "" : link(label, keys.length - 1); };
  // A paragraph's or item's picked sentences, else its first ones, in the doc's order; how many more
  // there are; and `upto`, how far from its start the doc's text runs on unbroken by a sentence picks leave out.
  const sentences = (block, keep) => {
    const whole = block.lines.join("\n"), body = bodyOf(block);
    if (hard(block)) return { drawn: whole, more: 0 };
    const ends = sentenceEnds(body), pick = picks?.get(body);
    const bold = (text) => pick?.bold.length ? embolden(text, pick.bold) : text;
    if (ends.length <= keep) return { drawn: block.lead + bold(body), more: 0 };
    const kept = pick?.order.slice(0, keep).sort((a, b) => a - b), chosen = kept && choose(body, ends, kept);
    const run = chosen ? kept.filter((k, n) => k === n).length : keep;
    return { drawn: block.lead + bold(chosen ?? body.slice(0, ends[keep - 1])), more: ends.length - keep, upto: block.lead.length + (ends[run - 1] ?? 0) };
  };
  const table = (block, columns) => {
    const rows = block.lines.map(cells);
    let less = rows[0].length > columns;
    const drawn = rows.map((row, r) => `${block.lead}| ${row.slice(0, columns).map((cell) => {
      const end = r < 2 ? cell.length : sentenceEnds(cell)[0];
      if (end < cell.length) less = true;
      return cell.slice(0, end);
    }).join(" | ")} |`).join("\n");
    return less ? { drawn, more: 1 } : { drawn: block.lines.join("\n"), more: 0 };
  };
  // The words inside a quote, folded the same way, each line quoted again. Its cuts open the whole
  // quote. A quote in a quote in a quote stays whole.
  const quote = (block, at, key, plain = bare) => {
    const whole = block.lines.join("\n");
    if (depth >= 2) return whole;
    const inner = fold(unquoted(block), at, undefined, picks, depth + 1, plain);
    if (!inner.keys.length && !inner.text.includes(OPEN)) return whole;
    if (plain && inner.keys.length) keys.push(key);
    // The inner text's links, not ones the doc wrote, become this text's.
    return (plain ? inner.text : inner.text.replace(OWN, (_m, label) => cut(key, label))).split("\n").map((l) => l ? `${block.lead}> ${l}` : `${block.lead}>`).join("\n");
  };

  if (level === 4) {
    for (let i = 0; i < blocks.length;) {
      let section = [];
      if (blocks[i].kind === "heading") put(blocks[i], blocks[i++].lines.join("\n"));
      while (i < blocks.length && blocks[i].kind !== "heading") section.push(blocks[i++]);
      const definitions = section.filter((b) => b.kind === "definition");
      section = section.filter((b) => b.kind !== "definition" && b.kind !== "rule");
      if (section.length) {
        const last = section.at(-1), body = markdown.slice(section[0].start, last.start + last.lines.join("\n").length), key = `section\n${body}`;
        if (opened.has(key)) {
          for (const b of section) { put(b, b.lines.join("\n")); }
          put(last, cut(key, "close"));
        } else {
          const first = section.find((b) => b.kind === "text" && indent(b.lines[0]) < 2 && picks?.get(bodyOf(b))?.point)
            ?? section.find((b) => b.kind === "text" || b.kind === "table" || b.kind === "quote");
          const said = first?.kind === "text" ? sentences(first, 1) : null;
          const drawn = !first ? "" : said ? said.drawn : first.kind === "table" ? table(first, 2).drawn
            : quote(first, 3, key, true);
          const more = countWords(body) - countWords(drawn);
          const less = section.length > 1 || withoutFolds(drawn) !== first?.lines.join("\n");
          if (first) put(first, drawn, said ? said.upto : picks && first.kind === "quote" && withoutFolds(drawn) !== first.lines.join("\n") ? 0 : undefined);
          if (less) {
            const rest = cut(key, more > 0 ? `+${more} word${more === 1 ? "" : "s"}` : "more");
            if (first?.kind === "text") text += ` ${rest}`; else put(first ?? section[0], rest);
          }
        }
      }
      for (const b of definitions) put(b, b.lines.join("\n"));
    }
  } else {
    for (let i = 0; i < blocks.length; i++) {
      const block = blocks[i], { kind, lead } = block, whole = block.lines.join("\n"), open = opened.has(whole);
      // Points keeps a list to its own items: what is nested in one opens with it.
      const nested = level === 3 && kind === "text" && lead.trim() ? inside(blocks, i) : [];
      if (nested.length) {
        const last = nested.at(-1), key = `item\n${markdown.slice(block.start, last.start + last.lines.join("\n").length)}`;
        if (opened.has(key)) {
          for (const b of [block, ...nested]) put(b, b.lines.join("\n"));
          put({ ...last, gap: true }, `${" ".repeat(columnOf(lead))}${cut(key, "close")}`);
          apart = true;
        } else {
          const { drawn, more, upto } = sentences(block, 1);
          put(block, `${drawn} ${cut(key, `+${more + nested.reduce((n, b) => n + (hard(b) ? 1 : sentenceEnds(bodyOf(b)).length), 0)}`)}`, upto);
        }
        i += nested.length;
      } else if (kind === "text") {
        const { drawn, more, upto } = sentences(block, level === 2 ? 2 : 1);
        put(block, !more ? drawn : open ? `${whole.trimEnd()} ${cut(whole, "close")}` : `${drawn} ${cut(whole, `+${more}`)}`, open ? undefined : upto);
      } else if (kind === "table") {
        const { drawn, more } = table(block, Infinity);
        put(block, !more ? drawn : `${open ? whole : drawn}\n\n${lead}${cut(whole, open ? "close" : "whole table")}`);
        apart = more > 0;
      } else if (kind === "code" && level === 3 && block.lines.length - 2 > LONG_CODE) {
        put({ ...block, gap: true }, open ? `${whole}\n\n${" ".repeat(lead.length)}${cut(whole, "close")}` : `${lead}${cut(whole, `+${block.lines.length - 2} lines of code`)}`);
        apart = true;
      } else if (kind === "quote") {
        const had = keys.length, drawn = quote(block, level, whole);
        const cuts = keys.length > had;
        if (cuts && open) keys.length = had;
        put(block, cuts && open ? `${whole}\n${lead}>\n${lead}> ${cut(whole, "close")}` : drawn, picks && cuts && !open ? 0 : undefined);
        apart = cuts;
      } else put(block, whole);
    }
  }
  return { text, keys, spots, level, shown: countWords(withoutFolds(text)), total: countWords(markdown) };
}

// The place in one text of a doc that shows what `offset` shows in another: `before` and `after`
// are their `fold` results, null for the full text. The block that starts at or before it, or the
// nearest one above that is still shown.
export function samePlace(before, after, offset) {
  const last = (spots, by, to) => { let hit = null; for (const s of spots) { if (s[by] > to) break; hit = s; } return hit; };
  const from = before ? last(before.spots, "at", offset)?.from ?? 0 : offset;
  return after ? last(after.spots, "from", from)?.at ?? 0 : from;
}

// How long the words take to read, at 230 a minute.
export function readingTime(words) {
  const seconds = words / 230 * 60;
  return seconds < 50 ? `${Math.max(5, Math.ceil(seconds / 5) * 5)} s` : `${Math.max(1, Math.round(seconds / 60))} min`;
}
