// FORK(astrolabe-doc): pure rules for Review, the view a draft is read back in: what is pointed out
// in it, one change kept or put back, where notes are saved and how they read there, and what is
// read aloud. No host calls here, so the tests import it.
import { prose, sentenceEnds, wordCount } from "./fold.js";
import { lineChanges } from "./plan.js";
import { STOCK_PHRASES } from "./phrases.js";

// A sentence longer than this many words is pointed out.
export const LONG_WORDS = 35;

// A longer text isn't looked through: the app gives a pane half a second at a time.
export const CHECK_MAX = 100000;

// Stock phrases as Read underlines them (crates/herdr-shell/src/fork_phrases.rs): whole words in any
// case, across line breaks and marks, either apostrophe and either hyphen. By first word, longest first.
const WORDS = /[\p{L}\p{N}]+(?:['’\u2011-][\p{L}\p{N}]+)*/gu;
const same = (w) => w.toLowerCase().replace(/’/g, "'").replace(/\u2011/g, "-");
const STOCK = new Map();
for (const phrase of STOCK_PHRASES.split("\n").map((p) => p.split(" ")).sort((a, b) => b.length - a.length)) STOCK.set(phrase[0], [...(STOCK.get(phrase[0]) ?? []), phrase]);

function stockIn(body, start) {
  const words = [...body.matchAll(WORDS)].map((m) => ({ at: m.index, end: m.index + m[0].length, word: same(m[0]) })), out = [];
  for (let i = 0; i < words.length; i++) {
    const hit = STOCK.get(words[i].word)?.find((phrase) => phrase.every((w, k) => words[i + k]?.word === w && (k === 0 || /^[\s*_]+$/.test(body.slice(words[i + k - 1].end, words[i + k].at)))));
    if (!hit) continue;
    out.push({ start: start + words[i].at, end: start + words[i + hit.length - 1].end });
    i += hit.length - 1;
  }
  return out;
}

// What is pointed out in a text as Read draws it, as ranges of it: { phrases, long }, or null when
// it is too long to look through.
export function pointedOut(text) {
  if (text.length > CHECK_MAX) return null;
  const phrases = [], long = [];
  for (const { kind, start, text: body } of prose(text)) {
    phrases.push(...stockIn(body, start));
    if (kind !== "text") continue;
    let from = 0;
    for (const end of sentenceEnds(body)) {
      const lead = /^\s*/.exec(body.slice(from, end))[0].length;
      if (wordCount(body.slice(from, end)) > LONG_WORDS) long.push({ start: start + from + lead, end: start + end });
      from = end;
    }
  }
  return { phrases, long };
}

// ---- one change ----

// `text` as lines that keep their own line breaks.
const linesOf = (text) => text.match(/[^\r\n]*(?:\r\n|\r|\n)|[^\r\n]+$/g) ?? [];

// `into` with change number `n` (from 0, as the list of changes shows them) taken from the other
// text: with `into` the doc as read, the change is kept, and with `into` the doc now, it is put
// back. Every other line stays as it is in `into`, to the byte. Null when there is no such change.
export function withChange(read, now, n, into) {
  const { rows, tooBig } = lineChanges(read, now);
  if (tooBig) return null;
  const old = linesOf(read), next = linesOf(now), keep = into === "read", out = [];
  const breaks = /\r\n|\r|\n/.exec(keep ? read : now)?.[0] ?? "\n";
  const add = (line) => { if (out.length && !/[\r\n]$/.test(out.at(-1))) out.push(breaks); out.push(line); };
  let i = 0, j = 0, group = -1, inside = false;
  for (const row of rows) {
    if (row.kind === "same") inside = false; else if (!inside) { inside = true; group++; }
    const was = row.before === null ? null : old[i++], is = row.after === null ? null : next[j++];
    const line = (inside && group === n) === keep ? is : was;
    if (line !== null) add(line);
  }
  return n >= 0 && n <= group ? out.join("") : null;
}

// ---- notes ----

const two = (n) => String(n).padStart(2, "0");
const stem = (file) => file.split("/").pop().replace(/\.(md|markdown)$/i, "");
const stamp = (d) => ({ day: `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`, time: `${two(d.getHours())}${two(d.getMinutes())}` });

// The notes file for `file` in `folder`, a new one each time they are saved. `again` counts up while the name is taken.
export function notesFile(folder, file, date, again = 0) {
  const { day, time } = stamp(date);
  return `${folder.replace(/\/$/, "")}/notes/inbox/${stem(file)}-${day}-${time}${again ? `-${again + 1}` : ""}.md`;
}

// Where a note's words stand in the draft as saved, as a line number, or null when they aren't there
// once: Read draws links and front matter in its own way.
function lineOf(source, note) {
  const words = (note.raw ?? note.quote ?? "").split("\n")[0].trim(), at = words ? source.indexOf(words) : -1;
  return at < 0 || source.indexOf(words, at + 1) >= 0 ? null : source.slice(0, at).split("\n").length;
}

// The notes as a markdown file: each says the line, the words it is about, then what to do.
export function notesText(path, source, notes, date) {
  const { day, time } = stamp(date);
  const quoted = (s) => s.split("\n").map((l) => `> ${l}`.trimEnd()).join("\n");
  const out = [`# Notes on ${path.split("/").pop()}`, "", `Draft: ${path}`, `Written: ${day} ${time.slice(0, 2)}:${time.slice(2)}`];
  notes.forEach((n, i) => {
    const line = n.quote ? lineOf(source, n) : null;
    out.push("", `## ${i + 1}. ${n.quote ? (line ? `Line ${line}` : "On these words") : "On the whole draft"}`, "");
    if (n.quote) out.push(quoted(n.quote), "");
    out.push(n.text);
  });
  return `${out.join("\n")}\n`;
}

// What the draft's agent is told once the notes are saved.
export const notesMessage = (path, notes, count) => `I left ${count} note${count === 1 ? "" : "s"} on ${path} in ${notes}. Make each change in the draft and leave the rest of it as it is. I'll read what changed and keep or put back each one.`;

// ---- read aloud ----

// The text a paragraph at a time, as it is said: { start, end, say }. Marks, addresses and tags are
// not read, and neither is code. `[[` goes too: `say` takes what follows it as an order.
export function spoken(text) {
  return prose(text).map(({ start, text: body }) => ({ start, end: start + body.length, say: body
    .replace(/^\s{0,3}#{1,6}\s+|^\s*>\s?/gm, "").replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/<\/?[a-z][^>]*>/gi, "")
    .replace(/[*`~\\]|\u2060|(?<![\p{L}\p{N}])_|_(?![\p{L}\p{N}])/gu, "").replace(/\[\[|\]\]/g, "").replace(/\s+/g, " ").trim() }))
    .filter(({ say }) => /[\p{L}\p{N}]/u.test(say));
}
