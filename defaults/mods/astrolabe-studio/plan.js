// FORK(astrolabe-studio): where a board draws, in board pixels: parts, boxes, the way a wire takes, what
// is under the pointer, and the view that shows it all. Pure, tested with board.js.

import { FINE, cells, isBox, nudge, wireLook } from "./core-board.js";
import { tidyUp } from "./core-board.js";
import { planTidy } from "./core-tidy.js";
import { along, routeWires } from "./core-wires.js";

export const CELL = { w: 150, h: 156 };
// A part's middle inside its cell, half its picture, and how far a wire ends from it.
export const PART = { x: 75, y: 62, half: 29, wire: 36, ring: 39, below: 82 };
const EDGE = 4, TOP = 34; // a box's edge inside its cells
export const BOX_HEAD = 44;
const PORT = 13, WIRE_HIT = 10; // how near a press must be
export const STEP = { x: CELL.w / FINE, y: CELL.h / FINE }; // a quarter cell
// How this pane draws wires, for core-wires.js. The parts of one cell, one above the other, may overlap by 3 at the edge.
const SIZE = { step: [STEP.x, STEP.y], head: BOX_HEAD - 8, port: 11, margin: 8, tip: 0, corner: 16, lane: 30, laneStep: 10, gap: [8, -3], room: 40 };
// Wires times parts. Past the first, a drag finds a new way only for the wires it pulls along; past the second, none
// goes around a part in its way.
const BUSY = 1500, FULL = 45000;
const APART = [CELL.w - PART.wire * 2, CELL.h - PART.wire - PART.below]; // what is empty between two parts, side by side and one above the other
const NAMED = 1; // the quarter cells a tidied box keeps free for its name
const PULL = 0.75; // a part let go this near a whole cell, in quarters, lands on it

// A node's place. Parts: { x, y } is the middle of the picture. Boxes: the frame. `shift`: { ids, dx, dy }
// while a drag holds some nodes.
export function placeOf(node, shift = null) {
  const c = cells(node);
  if (!c) return null;
  const dx = shift?.ids.has(node.id) ? shift.dx : 0, dy = shift?.ids.has(node.id) ? shift.dy : 0;
  const off = nudge(node);
  if (!isBox(node)) return { box: false, x: c.x * CELL.w + PART.x + off.x * STEP.x + dx, y: c.y * CELL.h + PART.y + off.y * STEP.y + dy };
  return { box: true, x: c.x * CELL.w + EDGE + dx, y: c.y * CELL.h + TOP + dy, w: c.w * CELL.w - EDGE * 2, h: c.h * CELL.h - TOP + EDGE };
}

// Where wires meet a place, for core-wires.js. A part is round, with its name below.
const ends = (p) => (p.box
  ? { box: true, l: p.x, r: p.x + p.w, t: p.y, b: p.y + p.h, x: p.x + p.w / 2, y: p.y + p.h / 2 }
  : { box: false, l: p.x - PART.wire, r: p.x + PART.wire, t: p.y - PART.wire, b: p.y + PART.below, x: p.x, y: p.y, round: PART.wire });

// How far a drag of (dx, dy) board pixels moves a part, in quarter cells. Whole cells pull a little, so a rough
// drop still lands tidy; `whole`: only they count, as for a box.
export function snap(node, dx, dy, whole = false) {
  const off = nudge(node), one = (at, moved) => { const to = at + moved, cell = Math.round(to / FINE) * FINE; return (whole || Math.abs(to - cell) < PULL ? cell : Math.round(to)) - at + 0; };
  return whole ? [Math.round(dx / CELL.w) * FINE + 0, Math.round(dy / CELL.h) * FINE + 0] : [one(off.x, dx / STEP.x), one(off.y, dy / STEP.y)];
}

const drawnBy = new WeakMap(); // board → its wires at rest: a board is never changed in place
const endsOf = (board, shift) => new Map(board.nodes.flatMap((n) => { const p = placeOf(n, shift); return p ? [[n.id, ends(p)]] : []; }));
// The room a wire's own words take.
const wordsOf = (link) => { const n = typeof link.label === "string" ? Math.min(link.label.length, 40) : 0; return n ? { w: Math.min(180, n * 7 + 12), h: 19 } : null; };

function routed(board, links, shift) {
  const looks = new Map(links.map((link) => [link.id, wireLook(link)])), plain = board.links.length * board.nodes.length > FULL;
  const ways = routeWires(links.map((link) => { const { route, bend } = looks.get(link.id); return { id: link.id, from: link.from, to: link.to, route, bend, words: wordsOf(link) }; }), endsOf(board, shift), SIZE, plain);
  return new Map(links.flatMap((link) => {
    const way = ways.get(link.id);
    if (!way) return [];
    const { steps, mid, axis, words } = way, half = (wordsOf(link)?.w ?? 0) / 2;
    return [[link.id, { link, look: looks.get(link.id), steps, mid, axis, x: words.x + (words.anchor === "start" ? half : words.anchor === "end" ? -half : 0), y: words.y }]];
  }));
}

// The whole board tidied, or only the picked nodes, for a window of width by height pixels: core-board.js tidyUp.
export function tidied(board, ids, width, height) {
  const links = board.links.map((l) => ({ from: l.from, to: l.to, words: wordsOf(l)?.w ?? 0 }));
  return tidyUp(board, ids, (nodes) => planTidy(nodes, links, { w: width, h: height }, { step: [STEP.x, STEP.y], gap: APART, head: NAMED }));
}

const busy = (board) => board.links.length * board.nodes.length > BUSY;

// Every wire that can be drawn: { link, look, steps, x, y, mid, axis }: its look (core-board.js wireLook), its way, where
// its words go, and its middle, which a hand can pull to bend it (`axis`: which way). One with an end that is gone or
// has no place can't be drawn.
// `base`: the board before a drag that gives a new one each time it moves, as bending a wire does.
export function wires(board, shift = null, base = board) {
  let rest = drawnBy.get(board);
  if (!rest && busy(board) && drawnBy.has(base)) {
    const was = new Set([...base.links, ...base.nodes]), stays = new Set(board.nodes.filter((n) => was.has(n)).map((n) => n.id)), old = drawnBy.get(base);
    const now = routed(board, board.links.filter((l) => !was.has(l) || !stays.has(l.from) || !stays.has(l.to)), null);
    return board.links.flatMap((l) => now.get(l.id) ?? old.get(l.id) ?? []);
  }
  if (!rest) drawnBy.set(board, rest = routed(board, board.links, null));
  if (!shift) return [...rest.values()];
  const moved = !busy(board) ? board.links : board.links.filter((l) => shift.ids.has(l.from) || shift.ids.has(l.to));
  const now = routed(board, moved, shift);
  return board.links.flatMap((l) => now.get(l.id) ?? rest.get(l.id) ?? []);
}

// The ways of wires that aren't on the board yet, around its parts: `links` { from, to }, each a node's id or a place.
export function waysOf(board, links) {
  const places = endsOf(board, null), id = (end, key) => { if (typeof end === "string") return end; places.set(key, ends(end)); return key; };
  const ways = routeWires(links.map((l, i) => ({ id: String(i), from: id(l.from, ` from ${i}`), to: id(l.to, ` to ${i}`), route: "curved", bend: 0 })), places, SIZE);
  return [...ways.values()];
}

// What a hand can pull on a picked wire: its two ends and its middle, [x, y] each.
export const knobsOf = (w) => ({ from: w.steps[0].slice(-2), mid: w.mid, to: w.steps[w.steps.length - 1].slice(-2) });

// The bend a wire takes when its middle is pulled by (dx, dy) board pixels. A corner has none.
export const bendBy = (w, dx, dy, most) => Math.max(-most, Math.min(most, w.look.bend + Math.round(w.axis === "x" ? dx / STEP.x : w.axis === "y" ? dy / STEP.y : 0))) + 0;

// The rectangle a way stays in: [left, top, right, bottom].
export function bounds(steps) {
  let l = Infinity, t = Infinity, r = -Infinity, b = -Infinity;
  for (const [, ...v] of steps) for (let i = 0; i < v.length; i += 2) { l = Math.min(l, v[i]); r = Math.max(r, v[i]); t = Math.min(t, v[i + 1]); b = Math.max(b, v[i + 1]); }
  return [l, t, r, b];
}

// Points along a way, close enough to measure to.
export const points = (steps) => along(steps);

function gap([px, py], [ax, ay], [bx, by]) {
  const dx = bx - ax, dy = by - ay, length = dx * dx + dy * dy;
  const s = length ? Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / length)) : 0;
  return Math.hypot(px - ax - s * dx, py - ay - s * dy);
}

// Whether a point is on a way.
export const onWay = (steps, x, y, scale = 1) => { const way = points(steps); return way.some((p, i) => i > 0 && gap([x, y], way[i - 1], p) <= WIRE_HIT / Math.min(1, scale)); };

// What is at a point: { type: "port" | "part" | "grip" | "box" | "wire" | "bend" | "end", id } or null, the nearest to the
// eye first. A box answers on its heading and its edge, so a press inside it still pans.
//   showPort: the ids whose wire handle shows. scale: the view's, so a wire is as easy to hit from afar.
//   picked: the id of the picked wire, whose ends and middle can be pulled.
export function hit(board, x, y, { showPort = new Set(), scale = 1, drawn = wires(board), picked = null } = {}) {
  const near = 1 / Math.min(1, scale), wire = picked && drawn.find((w) => w.link.id === picked);
  if (wire) for (const [end, at] of Object.entries(knobsOf(wire))) if (Math.hypot(x - at[0], y - at[1]) <= PORT * near) return { type: end === "mid" ? "bend" : "end", id: picked, end };
  const placed = board.nodes.flatMap((n) => { const p = placeOf(n); return p ? [{ n, p }] : []; });
  const parts = placed.filter(({ p }) => !p.box).reverse(), boxes = placed.filter(({ p }) => p.box).sort((a, b) => a.p.w * a.p.h - b.p.w * b.p.h);
  for (const { n, p } of parts) if (showPort.has(n.id) && Math.hypot(x - p.x - PART.ring, y - p.y) <= PORT * near) return { type: "port", id: n.id };
  for (const { n, p } of boxes) if (showPort.has(n.id)) {
    if (Math.hypot(x - p.x - p.w, y - p.y - p.h / 2) <= PORT * near) return { type: "port", id: n.id };
    if (Math.hypot(x - p.x - p.w, y - p.y - p.h) <= PORT * 1.5 * near) return { type: "grip", id: n.id };
  }
  for (const { n, p } of parts) if (Math.hypot(x - p.x, y - p.y) <= PART.ring || (Math.abs(x - p.x) < 62 && y > p.y && y < p.y + PART.below - 4)) return { type: "part", id: n.id };
  for (const { link, steps } of [...drawn].reverse()) {
    const way = points(steps);
    for (let i = 1; i < way.length; i++) if (gap([x, y], way[i - 1], way[i]) <= WIRE_HIT * near) return { type: "wire", id: link.id };
  }
  for (const { n, p } of boxes) {
    if (x < p.x - 6 || x > p.x + p.w + 6 || y < p.y - 6 || y > p.y + p.h + 6) continue;
    if (y < p.y + BOX_HEAD || x < p.x + 8 || x > p.x + p.w - 8 || y > p.y + p.h - 8) return { type: "box", id: n.id };
  }
  return null;
}

// The parts a dragged rectangle touches, and the boxes wholly in it: a box is mostly empty room.
export function inside(board, [x1, y1], [x2, y2]) {
  const l = Math.min(x1, x2), r = Math.max(x1, x2), t = Math.min(y1, y2), b = Math.max(y1, y2);
  return board.nodes.filter((n) => { const p = placeOf(n); if (!p) return false; const e = ends(p); return p.box ? e.l >= l && e.r <= r && e.t >= t && e.b <= b : e.l <= r && e.r >= l && e.t <= b && e.b >= t; }).map((n) => n.id);
}

// The part (or box edge) a wire dropped at a point goes to, more forgiving than a press.
export function dropAt(board, x, y) {
  const found = hit(board, x, y, { drawn: [] });
  if (found?.type === "part" || found?.type === "box") return found.id;
  const cell = cellAt(x, y);
  return board.nodes.find((n) => !isBox(n) && n.x === cell.x && n.y === cell.y)?.id ?? null;
}

export const cellAt = (x, y) => ({ x: Math.floor(x / CELL.w), y: Math.floor((y + 12) / CELL.h) });

export const ZOOM = { min: 0.35, max: 2 };
export const clampZoom = (s) => Math.max(ZOOM.min, Math.min(ZOOM.max, s));

// The view that shows the whole board in width by height, clear of the tray at its foot: { x, y, s },
// a board point p drawn at p * s + (x, y).
export function fit(board, width, height, foot = 72) {
  const all = board.nodes.flatMap((n) => { const p = placeOf(n); return p ? [p.box ? [p.x, p.y, p.x + p.w, p.y + p.h] : [p.x - 70, p.y - 46, p.x + 70, p.y + 86]] : []; });
  if (!all.length) return { x: width / 2 - CELL.w / 2, y: (height - foot) / 2 - PART.y, s: 1 };
  const lifted = wires(board).map((w) => Math.min(...w.steps.map((s) => s[s.length - 1])) - 8);
  const l = Math.min(...all.map((r) => r[0])), t = Math.min(...all.map((r) => r[1]), ...lifted), r = Math.max(...all.map((v) => v[2])), b = Math.max(...all.map((v) => v[3]));
  const s = Math.max(ZOOM.min, Math.min(1.25, (width - 40) / (r - l), (height - foot - 32) / (b - t)));
  return { x: (width - (l + r) * s) / 2, y: (height - foot - (t + b) * s) / 2, s };
}

// The view zoomed by `by`, holding the point under the pointer still.
export function zoomAt(view, by, px, py) {
  const s = clampZoom(view.s * by), k = s / view.s;
  return { x: px - (px - view.x) * k, y: py - (py - view.y) * k, s };
}

// The view moved just enough to show a node, or the same one.
export function reveal(view, node, width, height, foot = 72) {
  const p = node && placeOf(node);
  if (!p) return view;
  const [l, t, r, b] = p.box ? [p.x, p.y, p.x + p.w, p.y + p.h] : [p.x - 70, p.y - 46, p.x + 70, p.y + 86];
  const slide = (from, lo, hi, room) => (lo * view.s + from < 12 ? 12 - lo * view.s : hi * view.s + from > room - 12 ? Math.max(12 - lo * view.s, room - 12 - hi * view.s) : from);
  const x = slide(view.x, l, r, width), y = slide(view.y, t, b, height - foot);
  return x === view.x && y === view.y ? view : { ...view, x, y };
}
