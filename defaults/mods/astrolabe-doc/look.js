// FORK(astrolabe-doc): how Read draws the text, chosen in the Aa menu. Pure: no host calls.
import { isDark } from "./doc.js";

// One choice for every Doc pane, kept by the app as a shared value: { code }. Anything missing or
// odd takes its default.
export const LOOK_KEY = "astrolabe.doc.look";
export function lookOf(value) {
  const v = value && typeof value === "object" ? value : {};
  return { code: v.code !== false };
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
