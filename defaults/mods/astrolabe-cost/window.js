// FORK(astrolabe-cost): the rate-limit window as the Usage dial shows it: how much of it has gone,
// where its hours sit, and where the pace leads. Pure, so scripts/fork/astrolabe-cost.test.ts runs it
// on plain values.

import { WINDOW_MS, clock, percent, runsOutAt } from "./cost.js";

// Too early in a window its pace says nothing: a first big question reads as running out.
const EARLY = 0.1;
const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

// { start, gone } of a five-hour window, `gone` 0 to 1, or null: no limit, or a reset further off
// than five hours, so a window whose length nobody reported.
export function windowOf(limit, now) {
  if (!limit) return null;
  const start = limit.reset - WINDOW_MS;
  // A minute early is this clock running behind the one that set the reset.
  return now < start - 60000 ? null : { start, gone: Math.max(0, Math.min(1, (now - start) / WINDOW_MS)) };
}

// The hours inside a window from `start`: [{ deg, label }], degrees clockwise from the top, where
// the window starts and ends. The end's own hour is left out: the start's sits there.
export function hourMarks(start) {
  const first = new Date(start);
  if (first.getMinutes() || first.getSeconds() || first.getMilliseconds()) first.setHours(first.getHours() + 1, 0, 0, 0);
  const out = [];
  for (let at = first.getTime(); at < start + WINDOW_MS; at += 3600000) out.push({ deg: ((at - start) / WINDOW_MS) * 360, label: String(new Date(at).getHours() % 12 || 12) });
  return out;
}

// Where this pace leads, in words.
export function windowWords(limit, now) {
  if (!limit) return "No agent has reported its limit yet.";
  const at = windowOf(limit, now);
  if (!at) return `Resets ${DAYS[new Date(limit.reset).getDay()]} at ${clock(limit.reset)}.`;
  const resets = clock(limit.reset);
  if (limit.pct >= 100) return `Used up. It resets at ${resets}.`;
  const out = runsOutAt(limit, now);
  if (at.gone < EARLY || limit.pct <= 0) return `It resets at ${resets}.`;
  if (out) return `At this pace you run out at ${clock(out)}. It resets at ${resets}.`;
  return `At this pace you end at about ${percent(limit.pct / at.gone)} when it resets at ${resets}.`;
}
