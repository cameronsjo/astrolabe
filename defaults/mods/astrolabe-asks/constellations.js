// FORK(astrolabe-home): Home's sky, its pure parts: each project's agents as one constellation, and
// where each star, line and name goes. No import, so scripts/fork/astrolabe-sky.test.ts runs it on
// plain values. homelook.js draws what `place` returns.

// The shapes, by how many stars: points in a box one wide and one tall, and the lines between them.
const [ONE, TWO, THREE, FOUR, FIVE, SIX, SEVEN] = [
  { at: [[0.5, 0.5]], lines: [] },
  { at: [[0, 0.8], [1, 0.1]], lines: [[0, 1]] },
  { at: [[0, 0.75], [0.45, 0], [1, 0.6]], lines: [[0, 1], [1, 2]] },
  { at: [[0, 0.62], [0.36, 0], [0.63, 1], [1, 0.35]], lines: [[0, 1], [1, 2], [2, 3]] },
  { at: [[0, 0.2], [0.24, 0.9], [0.5, 0.35], [0.74, 1], [1, 0]], lines: [[0, 1], [1, 2], [2, 3], [3, 4]] },
  { at: [[0, 0.7], [0.27, 0.3], [0.5, 0], [0.58, 0.68], [1, 0.36], [0.86, 1]], lines: [[0, 1], [1, 2], [1, 3], [3, 4], [3, 5]] },
  { at: [[0, 0], [0.2, 0.14], [0.38, 0.3], [0.57, 0.42], [0.62, 0.9], [0.96, 1], [1, 0.5]], lines: [[0, 1], [1, 2], [2, 3], [3, 4], [4, 5], [5, 6], [6, 3]] },
];
// Eight and up: a ring with one star inside, then the stars that hang off it.
const RING = {
  at: [[0.17, 0.2], [0.4, 0], [0.66, 0.11], [0.87, 0.39], [0.78, 0.82], [0.51, 0.95], [0.25, 0.75], [0.53, 0.49], [1, 1], [0, 1], [1, 0.08], [0, 0.48]],
  lines: [[0, 1], [1, 2], [2, 3], [3, 4], [4, 5], [5, 6], [6, 0], [1, 7], [7, 5], [4, 8], [6, 9], [2, 10], [0, 11]],
};
export const STARS_MAX = RING.at.length;
export function shape(n) {
  const small = [null, ONE, TWO, THREE, FOUR, FIVE, SIX, SEVEN][n];
  if (small) return small;
  const count = Math.min(n, STARS_MAX);
  return { at: RING.at.slice(0, count), lines: RING.lines.filter(([a, b]) => a < count && b < count) };
}

// How wide and tall a shape of `n` stars is drawn, given the room.
const wide = (n) => (n < 2 ? 0 : Math.min(320, 130 + 28 * (n - 1)));
const tall = (n) => (n < 2 ? 0 : Math.min(170, 48 + 14 * (n - 1)));

// Under a shape: the name of a star that needs you, then the project's name and its counts.
const NAMES = 48;
const LABEL = 40;
export const CELL_MIN = NAMES + LABEL + 40;
// Between two constellations, and from the sides of the sky.
const GAP = 40;
const SIDE = 56;
const COLUMN = 420;
export const NAME_W = 150;

// "2 need you, 1 working": what a constellation is doing, in the order that matters.
export function doing(rows) {
  const n = (status) => rows.filter((r) => r.status === status).length;
  const [held, working, done, idle] = ["blocked", "working", "done", "idle"].map(n);
  const loud = [held && `${held} ${held === 1 ? "needs" : "need"} you`, working && `${working} working`].filter(Boolean);
  return (loud.length ? loud : [done && `${done} done`, idle && `${idle} idle`].filter(Boolean)).join(", ");
}

// The stars of one project: the ones that need you first when there are more than a shape holds, then
// by key, so a star keeps its place when its state changes.
export function starsOf(rows) {
  const byKey = (a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0);
  return [...rows].sort((a, b) => Number(b.needs) - Number(a.needs) || byKey(a, b)).slice(0, STARS_MAX).sort(byKey);
}

const over = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;

// Whether a line runs through the middle of a name's box, where its words are.
const crosses = ([x0, y0, x1, y1], box) => {
  const steps = 24;
  for (let i = 0; i <= steps; i++) {
    const x = x0 + ((x1 - x0) * i) / steps, y = y0 + ((y1 - y0) * i) / steps;
    if (Math.abs(x - box.x - box.w / 2) < box.w / 3 && y > box.y && y < box.y + box.h) return true;
  }
  return false;
};

// Where everything goes in a sky `width` by `height` px.
//   groups: [{ id, rows: [{ key, name, status, needs }] }] in the projects' order.
//   → [{ id, stars: [{ row, x, y, name }], lines: [[x0, y0, x1, y1]], left, room, words }], `words` the top
//   of the project's name and `left` its left edge, `room` px wide at most; `name` the top of the name of a star that needs you, null without room for one.
export function place(groups, width, height) {
  const all = groups.filter((g) => g.rows.length > 0);
  if (!all.length || width < 2 * SIDE + 160 || height < CELL_MIN) return [];
  const columns = Math.max(1, Math.min(3, all.length, Math.floor((width - SIDE) / COLUMN)));
  const most = columns * Math.max(1, Math.floor((height + GAP) / (CELL_MIN + GAP)));
  // Too many projects for the sky: the ones that need you, then the ones at work. The list has them all.
  const weight = (g) => (g.rows.some((r) => r.needs) ? 2 : g.rows.some((r) => r.status === "working") ? 1 : 0);
  const kept = new Set([...all].sort((a, b) => weight(b) - weight(a)).slice(0, most));
  const shown = all.filter((g) => kept.has(g)).map((g) => ({ ...g, stars: starsOf(g.rows) }));
  const rows = [];
  for (let i = 0; i < shown.length; i += columns) rows.push(shown.slice(i, i + columns));
  const heights = rows.map((r) => Math.max(...r.map((g) => tall(g.stars.length))));
  // Shapes give up height, all by the same share, before one is left out.
  const under = rows.length * (NAMES + LABEL) + (rows.length - 1) * GAP;
  const k = Math.min(1, Math.max(0.2, (height - under) / Math.max(1, heights.reduce((a, b) => a + b, 0))));
  const used = under + heights.reduce((a, b) => a + b * k, 0);
  const cell = (width - SIDE) / columns;
  const out = [];
  let y = Math.max(0, (height - used) * 0.35);
  rows.forEach((row, r) => {
    row.forEach((g, c) => {
      const n = g.stars.length, form = shape(n);
      const w = Math.min(wide(n), cell - 2 * SIDE), h = tall(n) * k;
      // One under the other they lean left, then right, so the sky isn't a column.
      const lean = columns === 1 ? (r % 2 ? 0.7 : 0.3) : 0.5;
      const from = SIDE / 2 + c * cell, x = from + SIDE + Math.max(0, cell - 2 * SIDE - w) * lean;
      const top = y + (heights[r] * k - h) / 2;
      // Every other one is turned over, so two projects as large as each other differ.
      const flip = out.length % 2 === 1;
      const at = form.at.map(([px, py]) => [x + (flip ? 1 - px : px) * w, top + py * h]);
      const stars = g.stars.map((s, i) => ({ row: s, x: at[i][0], y: at[i][1], name: null }));
      const lines = form.lines.map(([a, b]) => [...at[a], ...at[b]]);
      const taken = stars.map((s) => ({ x: s.x - 14, y: s.y - 14, w: 28, h: 28 }));
      // A name may reach the sky's own edge, but not into the next column.
      const low = c === 0 ? 0 : from, high = c === columns - 1 ? width : from + cell;
      for (const s of stars) {
        if (!s.row.needs || s.x - NAME_W / 2 < low || s.x + NAME_W / 2 > high) continue;
        // Under its star, or over it when a line runs through the words there and not above.
        const spots = [s.y + 20, s.y - 38].map((top) => ({ x: s.x - NAME_W / 2, y: top, w: NAME_W, h: 18 })).filter((box) => !taken.some((o) => over(box, o)));
        const box = spots.find((o) => !lines.some((l) => crosses(l, o))) ?? spots[0];
        if (!box) continue;
        s.name = box.y;
        taken.push(box);
      }
      // Right under the shape, or under the last name there.
      const words = Math.max(top + h + 20, ...stars.filter((s) => s.name > s.y).map((s) => s.y + NAMES));
      const left = n < 2 ? x - 14 : x;
      out.push({ id: g.id, stars, lines, left, room: from + cell - left, words });
    });
    y += heights[r] * k + NAMES + LABEL + GAP;
  });
  return out;
}

// "Two need you": the count in words up to twelve, as a heading.
const WORDS = ["", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten", "Eleven", "Twelve"];
export function headline(n) {
  const count = Number.isInteger(n) && n > 0 ? Math.min(n, 999) : 0;
  if (!count) return "Nothing needs you";
  return `${WORDS[count] ?? count} ${count === 1 ? "needs" : "need"} you`;
}

// How the view splits its room: the list's width, and the sky's beside it (0: no room for one).
export function split(width, height) {
  const list = Math.min(612, Math.max(420, Math.round(width * 0.54)));
  return width - list >= 2 * SIDE + 160 && height >= 420 ? { list, sky: width - list } : { list: Math.min(760, width), sky: 0 };
}

// Stars: [left %, top %, size px, opacity]. Fixed, so they don't jump between draws.
export const STARS = [
  [53, 7, 2, 0.5], [57, 31, 2, 0.35], [59, 14, 1, 0.7], [61, 58, 2, 0.35], [63, 4, 2, 0.5], [65, 22, 1, 0.7], [66, 70, 2, 0.35], [68, 11, 2, 0.5],
  [71, 3, 1, 0.7], [74, 8, 2, 0.35], [77, 74, 1, 0.5], [79, 5, 2, 0.5], [82, 12, 1, 0.7], [84, 2, 2, 0.35], [86, 69, 2, 0.35], [88, 7, 2, 0.7],
  [90, 17, 1, 0.5], [92, 4, 2, 0.5], [93, 30, 2, 0.35], [95, 12, 1, 0.7], [96, 47, 2, 0.5], [97, 22, 2, 0.35], [98, 62, 1, 0.7], [94, 58, 2, 0.35],
];
