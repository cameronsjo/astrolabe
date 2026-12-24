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

// One choice for every Doc pane, kept by the app as a shared value: { size, words, kinds, stock, code },
// where `size` is the body text's, `words` is whether words are colored, `kinds` which of them and `stock` whether stock
// phrases (phrases.js) are underlined. Anything missing or odd takes its
// default.
export const LOOK_KEY = "astrolabe.doc.look";
export function lookOf(value) {
  const v = value && typeof value === "object" ? value : {};
  const kinds = KINDS.map(([kind]) => kind);
  return { size: SIZES.includes(v.size) ? v.size : BODY, words: v.words === true, kinds: Array.isArray(v.kinds) ? kinds.filter((kind) => v.kinds.includes(kind)) : kinds, stock: v.stock === true, code: v.code !== false };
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

// Code in the theme's own colors, for TextView's code_color. A dark theme's bright half of the
// ansi colors and a light theme's normal half are the ones that read on the page.
export function codeColors(t) {
  const c = (n) => t[`ansi${isDark(t) ? n + 8 : n}`];
  return [
    ["comment", t.dim], ["string", c(2)], ["number", c(3)], ["keyword", c(5)], ["boolean", c(3)],
    ["constant", c(3)], ["function", c(6)], ["type", c(4)], ["operator", t.muted],
  ].filter(([, color]) => typeof color === "string");
}
