// FORK(astrolabe-doc): how Read draws the text, chosen in the Aa menu. Pure: no host calls.
import { isDark } from "./doc.js";

// The parts of speech words are colored by, in the menu's order: TextView's word_color kind, the
// menu's name for it, and its color on a dark and on a light page. The colors are the "Cameron"
// preset of the Artificer theme for Obsidian, the same hues at one lightness for each page.
export const KINDS = Object.freeze([
  ["noun", "Nouns", "#ff8d76", "#ad3d2a"], ["verb", "Verbs", "#00c8f9", "#0077a5"], ["adjective", "Adjectives", "#e8a628", "#955800"],
  ["adverb", "Adverbs", "#c39dff", "#764eaf"], ["conjunction", "Conjunctions", "#56d089", "#007f3e"],
]);

// The sizes the text can be read at (px). BODY is the app's body size, where it starts.
export const BODY = 13;
export const SIZES = Object.freeze([11, 12, 13, 14, 15, 16, 18, 20, 22]);

// What Customize offers, in its order: the look's field, the row's name and its choices.
export const OPTIONS = Object.freeze([
  ["font", "Font", ["Geist", "Serif", "Mono"]], ["line", "Line spacing", ["Tight", "Normal", "Loose"]], ["width", "Text width", ["Narrow", "Normal", "Full"]],
  ["head", "Headings", ["Small", "Normal", "Big"]], ["hstyle", "Heading style", ["Plain", "Color", "Line"]], ["table", "Tables", ["Grid", "Lines"]],
  ["bullet", "Bullets", ["Quiet", "Color"]], ["quote", "Quotes", ["Bar", "Filled"]],
]);

// The ready-made styles. Standard is the text as the app draws it with nothing set.
// Each has a size, so another size is a change from the style, and picking a style sets its size.
const STANDARD = { size: BODY, font: "Geist", line: "Normal", width: "Normal", head: "Normal", hstyle: "Plain", table: "Grid", bullet: "Quiet", quote: "Bar" };
export const STYLES = Object.freeze({
  Standard: STANDARD,
  Compact: { ...STANDARD, size: 12, line: "Tight", head: "Small", table: "Lines" },
  Book: { ...STANDARD, size: 16, font: "Serif", line: "Loose", table: "Lines" },
  Strong: { ...STANDARD, size: 14, head: "Big", hstyle: "Color", table: "Lines", bullet: "Color", quote: "Filled" },
});

// The name of the style a look is, or null once something in it was changed.
export function styleOf(look) {
  return Object.keys(STYLES).find((name) => Object.entries(STYLES[name]).every(([field, value]) => look[field] === value)) ?? null;
}

// The color that marks headings, bullets and quotes: a theme that keeps its accent for "needs you"
// names a hue for the rest.
export const tint = (t) => t.hue2 ?? t.accent;

// The box around the text: its font (null: the app's) and line height (null: the app's).
export function textBox(look, mono) {
  return { family: { Serif: "Georgia", Mono: mono }[look.font] ?? null, line: { Tight: 1.4, Loose: 1.85 }[look.line] ?? null };
}

// How wide the text column gets on a wide pane, padding included; null is as wide as the pane.
// Normal stops near 72 characters a line at the starting size.
export const columnWidth = (look) => look.width === "Full" ? null : look.width === "Narrow" ? 544 : 680;

// The look as TextView's text_part calls: [part, property, value]. The app draws headings at 1.8,
// 1.33 and 1.13 times the body and leaves 0.75 rem below a paragraph,
// which grows with the text here so a big size doesn't look cramped. A filled quote takes
// the tint code blocks have: a theme's `surface` is often the page's own color.
export function textParts(look, t) {
  const em = (n) => Math.round(look.size * n * 10) / 10;
  const heads = { Big: [2.15, 1.6, 1.25], Small: [1.4, 1.15, 1] }[look.head] ?? [];
  return [
    ["code", "size", look.size],
    ["paragraph", "gap", ({ Tight: 0.525, Loose: 1.125 }[look.line] ?? 0.75) * look.size / BODY],
    ...heads.map((n, i) => [`heading${i + 1}`, "size", em(n)]),
    ...(look.hstyle === "Color" ? [["heading", "color", tint(t)]] : []),
    ...(look.hstyle === "Line" ? [["heading2", "line", t.border]] : []),
    ...(look.table === "Lines" ? [["table", "lines", t.dim]] : []),
    ...(look.bullet === "Color" ? [["list", "color", tint(t)]] : []),
    ...(look.quote === "Filled" ? [["quote", "fill", t.hover], ["quote", "bar", tint(t)]] : []),
  ];
}

// Agent messages in the chat pane are drawn by the app (src/fork/text_look.rs), which knows no
// styles: it gets the look worked out, under this key, with theme color names for the app to look
// up as it draws. Null leaves chat as it is.
export const CHAT_KEY = "astrolabe.chat.text";
const NAMES = { accent: "tint", border: "border", dim: "dim", hover: "hover" };
export function chatText(look, mono) {
  if (!look.chat || styleOf(look) === "Standard") return null;
  return { size: look.size, ...textBox(look, mono), parts: textParts(look, NAMES) };
}

// One choice for every Doc pane, kept by the app as a shared value: { size, chat, words, kinds, stock, code }
// and a field for each of OPTIONS, where `size` is the body text's, `chat` whether chat follows it all, `words` is whether words are colored, `kinds` which of them and `stock` whether stock
// phrases (phrases.js) are underlined. Anything missing or odd takes its
// default.
export const LOOK_KEY = "astrolabe.doc.look";
export function lookOf(value) {
  const v = value && typeof value === "object" ? value : {};
  const kinds = KINDS.map(([kind]) => kind);
  const style = Object.fromEntries(OPTIONS.map(([field, , choices]) => [field, choices.includes(v[field]) ? v[field] : STANDARD[field]]));
  return { size: SIZES.includes(v.size) ? v.size : BODY, ...style, chat: v.chat !== false, words: v.words === true, kinds: Array.isArray(v.kinds) ? kinds.filter((kind) => v.kinds.includes(kind)) : kinds, contractions: v.contractions === true, weakVerbs: v.weakVerbs === true, stock: v.stock === true, code: v.code !== false };
}

// The look one size up (`by` 1) or down (-1), or null at the end of the sizes.
export function stepSize(look, by) {
  const size = SIZES[SIZES.indexOf(look.size) + by];
  return size === undefined ? null : { ...look, size };
}

// The size keys, as nextCommand() hands them over: the look to change to, or null for no change.
export function sizeCommand(look, command) {
  if (command === "bigger-text") return stepSize(look, 1);
  if (command === "smaller-text") return stepSize(look, -1);
  return command === "reset-text-size" && look.size !== BODY ? { ...look, size: BODY } : null;
}

// Every Doc pane on screen hears one press of a size key, and they share one size. The first to
// act signs it under STEP_KEY as { by, at }; the others see the signature and leave the press alone.
export const STEP_KEY = "astrolabe.doc.stepped";
export function answered(step, me, now) {
  return Boolean(step) && step.by !== me && Math.abs(now - step.at) < 100;
}

// A press on a kind's row. With words off it turns them on for that kind alone; the last kind
// taken out turns them off, with all of them back for the next time.
export function toggleKind(look, kind) {
  if (!look.words) return { ...look, words: true, kinds: [kind] };
  const kinds = look.kinds.includes(kind) ? look.kinds.filter((k) => k !== kind) : [...look.kinds, kind];
  return kinds.length ? { ...look, kinds } : { ...look, words: false, kinds: KINDS.map(([k]) => k) };
}

// Every kind with its color on this page: [kind, menu name, color].
export function wordColors(t) {
  const dark = isDark(t);
  return KINDS.map(([kind, name, onDark, onLight]) => [kind, name, dark ? onDark : onLight]);
}

// Active TextView word_color pairs for the current look, including optional verb toggles.
export function activeWordColors(t, look) {
  if (!look.words) return [];
  const out = [];
  for (const [kind, , color] of wordColors(t)) {
    if (!look.kinds.includes(kind)) continue;
    out.push([kind, color]);
    if (kind === "verb") {
      if (look.weakVerbs) out.push(["weak_verb", `${color}73`]);
      if (look.contractions) out.push(["contracted_verb", color]);
    }
  }
  return out;
}

// Code in the theme's own colors, for TextView's code_color. A dark theme's bright half of the
// ansi colors and a light theme's normal half are the ones that read on the page.
export function codeColors(t) {
  const c = (n) => t[`ansi${isDark(t) ? n + 8 : n}`];
  return [
    ["comment", t.dim], ["string", c(2)], ["number", c(3)], ["keyword", c(5)], ["boolean", c(3)],
    ["constant", c(3)], ["function", c(6)], ["type", c(4)], ["operator", t.muted],
  ].filter(([, color]) => typeof color === "string");
}
