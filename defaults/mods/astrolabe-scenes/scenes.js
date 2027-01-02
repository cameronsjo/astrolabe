// FORK(scenes): what the pictures of a project's scenes show. Pure, no imports: tested in bun
// (scripts/fork/astrolabe-scenes.test.ts). The scenes come from the window as the shared value
// "astrolabe.scenes.now" (src/window/fork_scenes.rs): { tab, project, scenes: [{ name, view }], at,
// changed, off: [{ pane, kind, word? }] }. A view is { weight, what }, where `what` is
// { row: [view] }, { column: [view] }, "agent", "terminal", { web: … } or { mod: { name } }.

// A picture's size, and the space between its panes (px).
export const PICTURE = Object.freeze({ w: 96, h: 60, gap: 2 });

const inside = (view) => view?.what?.row ?? view?.what?.column ?? null;

export function kindOf(view) {
  const what = view?.what;
  if (typeof what === "string") return what;
  return what?.web ? "web" : what?.mod ? "mod" : "pane";
}

const share = (view) => (Number.isFinite(view?.weight) && view.weight > 0 ? view.weight : 1);

// The panes of a view as boxes in a w × h picture: [{ kind, mod, x, y, w, h }], whole pixels.
export function boxes(view, w = PICTURE.w, h = PICTURE.h, gap = PICTURE.gap, x = 0, y = 0) {
  const parts = inside(view);
  if (!parts?.length) return view ? [{ kind: kindOf(view), mod: view.what?.mod?.name ?? null, x, y, w, h }] : [];
  const across = Boolean(view.what.row);
  const room = (across ? w : h) - gap * (parts.length - 1);
  const all = parts.reduce((sum, p) => sum + share(p), 0);
  const out = [];
  let at = 0, seen = 0;
  parts.forEach((part, i) => {
    seen += share(part);
    // From running totals, so rounding never leaves a gap at the end.
    const end = Math.round((room * seen) / all);
    const size = end - (at - gap * i);
    out.push(...(across ? boxes(part, size, h, gap, x + at, y) : boxes(part, w, size, gap, x, y + at)));
    at += size + gap;
  });
  return out;
}

const list = (words) => (words.length < 2 ? words.join("") : `${words.slice(0, -1).join(", ")} and ${words.at(-1)}`);

// What is off screen, in a line: "The terminal is off screen and still running." Null for nothing.
export function offLine(off) {
  if (!Array.isArray(off) || !off.length) return null;
  const terminals = off.filter((o) => o.kind === "terminal").length;
  const words = [];
  if (terminals) words.push(terminals === 1 ? "terminal" : `${terminals} terminals`);
  const pages = off.filter((o) => o.kind === "web").length;
  if (pages) words.push(pages === 1 ? "web page" : `${pages} web pages`);
  for (const o of off) if (o.kind === "mod" && o.word && !words.includes(o.word.toLowerCase())) words.push(o.word.toLowerCase());
  if (!words.length) return null;
  const shown = words.length > 3 ? [...words.slice(0, 2), `${words.length - 2} more`] : words;
  const one = shown.length === 1 && terminals < 2 && pages < 2 && !["agents", "changes", "decisions", "files", "results"].includes(shown[0]);
  const line = list(shown);
  // Only a terminal runs something. A page or a document waits as it was left.
  const how = terminals ? (one ? "is off screen and still running" : "are off screen and still running") : one ? "is off screen, as you left it" : "are off screen, as you left them";
  return /^\d/.test(line) ? `${line} ${how}.` : `The ${line} ${how}.`;
}

// The shared value made safe to draw: always a list, and the shown scene's place in it (-1: none).
export function read(now) {
  const scenes = Array.isArray(now?.scenes) ? now.scenes.filter((s) => typeof s?.name === "string" && s.view) : [];
  return { tab: now?.tab ?? null, scenes, at: scenes.findIndex((s) => s.name === now?.at), changed: now?.changed === true, off: Array.isArray(now?.off) ? now.off : [] };
}

// How long each kind of strip stays (ms). The pointer on it holds it.
export const STAY = Object.freeze({ flash: 1600, review: 14000, choose: Infinity });

// Whether a strip is over: its time is up, or a change it asks about was dealt with.
export function over(part, now, until, clock, held) {
  if (part === "review" && !now.changed) return true;
  return !held && clock >= until;
}
