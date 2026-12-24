// FORK(astrolabe-projects): the first-open view's pure parts (Linear CAM-2612): the last
// session record, its words, and the band's fixed art. No herdr import, so
// scripts/fork-mods.test.ts runs each on plain fixtures. main.js draws what these return.

import { mix, rgb } from "./draw.js";

// The space palette's order (astrolabe-agents/tree.js PALETTE). A project's color dot uses
// its position in the file, which is the color its space gets when spaces open in file order.
export const DOTS = ["ansi6", "ansi3", "ansi4", "ansi5", "ansi2", "ansi1"];
export const dotOf = (position) => DOTS[(Math.max(1, Number(position) || 1) - 1) % DOTS.length];

// A program's letter mark and its color token: Claude Code C, Codex X, pi P, else the first
// letter of its name on a neutral mark.
const MARKS = { claude: ["C", "ansi13"], codex: ["X", "ansi6"], pi: ["P", "ansi14"] };
export function markOf(key, name) {
  const m = MARKS[String(key ?? "").toLowerCase()];
  if (m) return { letter: m[0], color: m[1] };
  const first = Array.from(String(name ?? "").trim())[0];
  return { letter: first ? first.toUpperCase() : "?", color: null };
}

// Text drawn on one line: control, format and bidi characters dropped, cut to `n`.
const clip = (v, n) => {
  if (typeof v !== "string") return "";
  return Array.from(v.replace(/[\p{Cc}\p{Cf}\u{2028}\u{2029}]+/gu, " ").trim()).slice(0, n).join("");
};

// The record of one agent, as the last-session line shows it. Its name is the pane's or the
// tab's name, else the program's: never the terminal title, which can carry anything.
// `cwd`: its pane's folder, or null. → {name, program, key, folder} or null.
export function sessionOf(a, cwd) {
  const program = clip(a?.program?.name, 40) || clip(a?.app, 40);
  // A tab named from the title (name-sync does that for Claude Code) counts as the title, and an
  // unnamed tab's name is its position ("1", "2"), which names nothing.
  const tab = clip(a?.tab_name, 40);
  const named = tab && !/^\d+$/.test(tab) && tab !== clip(a?.title, 40);
  const name = clip(a?.pane_name, 40) || (named ? tab : "") || program;
  if (!name) return null;
  return { name, program, key: clip(a?.program?.key ?? a?.app, 20), folder: typeof cwd === "string" && cwd.startsWith("/") ? clip(cwd, 400) : null };
}

const FINISHED = new Set(["done", "idle"]);

// The newest finished session after one look at the agents. `before`: {address: session} from
// the last look; `now`: this look's local agents with their sessions ([{a, s}]); `at`: the
// time of this look. An agent that left since the last look finished at `at`; one done or
// idle finished at its `since`. → {seen, latest} — latest: {…session, at} or null.
export function lookAt(before, now, at) {
  const seen = {};
  let latest = null;
  const take = (s, t) => { if (s && Number.isFinite(t) && (!latest || t > latest.at)) latest = { ...s, at: t }; };
  for (const { a, s } of now) {
    if (!s) continue;
    seen[a.address] = s;
    if (FINISHED.has(a.status) && a.since != null) take(s, Number(a.since));
  }
  for (const [address, s] of Object.entries(before ?? {})) if (!Object.hasOwn(seen, address)) take(s, at);
  return { seen, latest };
}

// The last-session file's text, checked: {name, program, key, folder, at} or null.
export function parseLast(text) {
  let v;
  try { v = JSON.parse(String(text ?? "")); } catch { return null; }
  if (!v || typeof v !== "object" || !Number.isFinite(v.at) || v.at <= 0) return null;
  const name = clip(v.name, 40);
  if (!name) return null;
  return { name, program: clip(v.program, 40), key: clip(v.key, 20), folder: typeof v.folder === "string" && v.folder.startsWith("/") ? clip(v.folder, 400) : null, at: v.at };
}

export const lastText = (s) => `${JSON.stringify({ name: s.name, program: s.program, key: s.key, folder: s.folder, at: s.at }, null, 2)}\n`;

// "finished today, 9:05 am", "finished yesterday, 6:40 pm", "finished Monday, 6:40 pm", or
// "finished Dec 1, 6:40 pm" past a week. Local time; `now` and `at` in epoch ms.
const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
export function finishedWords(at, now) {
  const d = new Date(at);
  const h = d.getHours();
  const time = `${h % 12 || 12}:${String(d.getMinutes()).padStart(2, "0")} ${h < 12 ? "am" : "pm"}`;
  const midnight = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((midnight(new Date(now)) - midnight(d)) / 86400000);
  const day = days <= 0 ? "today" : days === 1 ? "yesterday" : days < 7 ? DAYS[d.getDay()] : `${MONTHS[d.getMonth()]} ${d.getDate()}`;
  return `finished ${day}, ${time}`;
}

// The sky's top color: the design's night purple on a dark sheet; a faint dusk on a light one,
// so the light theme doesn't get a dark strip.
export const NIGHT = "#221d32";
export const DUSK = "#b9b4c9";

// The sky over the home view, fading into the sheet with no edge: a few two-color steps, each
// [top %, height %, from, to], that ease out (most of the change near the top). The painter
// takes two colors per gradient, so the curve is drawn as steps.
const EASE = [[0, 1], [30, 0.7], [60, 0.35], [82, 0.12], [100, 0]];
export function skySteps(canvas) {
  const c = rgb(canvas);
  const top = c && (c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114) > 140 ? DUSK : NIGHT;
  return EASE.slice(1).map(([at, k], i) => {
    const [from, kFrom] = EASE[i];
    return [from, at - from, mix(top, canvas, kFrom), mix(top, canvas, k)];
  });
}

// Stars in the band: [left %, top %, size px, opacity].
export const STARS = [
  [7, 18, 3, 0.7], [15, 52, 2, 0.4], [23, 12, 3, 0.5], [31, 38, 2, 0.3], [44, 9, 2, 0.6], [57, 22, 3, 0.4],
  [66, 8, 2, 0.7], [72, 44, 3, 0.3], [81, 16, 3, 0.6], [88, 34, 2, 0.4], [94, 11, 3, 0.5],
];

// The mascot, a corgi asleep in a space helmet: three layers drawn on one grid, 26 px rows of a
// 20 px monospace font. `body` in the accent color, `snore` and `helmet` muted.
export const MASCOT = {
  body: ["", "", "         ▗▙▗▙", " ▟███████████▙", "▄████████████▙"],
  snore: ["", "              z", "                z"],
  helmet: ["        ╭──────╮", "        │      │", "        │      │", "        ╰──────╯"],
};
