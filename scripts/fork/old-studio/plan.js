// FORK(astrolabe-studio): where a board draws, in board pixels: parts, boxes, the way a wire takes, what
// is under the pointer, and the view that shows it all. Pure, tested with board.js.

import { cells, isBox } from "./board.js";

export const CELL = { w: 150, h: 156 };
// A part's middle inside its cell, half its picture, and how far a wire ends from it.
export const PART = { x: 75, y: 62, half: 29, wire: 36, ring: 39, below: 82 };
const EDGE = 4, TOP = 34; // a box's edge inside its cells
export const BOX_HEAD = 44;
const PORT = 13, WIRE_HIT = 10; // how near a press must be
const LIFT = 36, BEND = 16; // a wire that goes back runs this far over the parts, with corners this round

// A node's place. Parts: { x, y } is the middle of the picture. Boxes: the frame. `shift`: { ids, dx, dy }
// while a drag holds some nodes.
export function placeOf(node, shift = null) {
  const c = cells(node);
  if (!c) return null;
  const dx = shift?.ids.has(node.id) ? shift.dx : 0, dy = shift?.ids.has(node.id) ? shift.dy : 0;
  if (!isBox(node)) return { box: false, x: c.x * CELL.w + PART.x + dx, y: c.y * CELL.h + PART.y + dy };
  return { box: true, x: c.x * CELL.w + EDGE + dx, y: c.y * CELL.h + TOP + dy, w: c.w * CELL.w - EDGE * 2, h: c.h * CELL.h - TOP + EDGE };
}

// Where wires meet a place, side by side.
const ends = (p) => (p.box
  ? { l: p.x, r: p.x + p.w, t: p.y, b: p.y + p.h, x: p.x + p.w / 2, y: p.y + p.h / 2 }
  : { l: p.x - PART.wire, r: p.x + PART.wire, t: p.y - PART.wire, b: p.y + PART.below, x: p.x, y: p.y });

// The way from one place to another: steps ["M"|"L", x, y] and ["C", x1, y1, x2, y2, x, y], and where its
// words go. `between`: true when something sits on the straight line, so the wire goes over it.
export function route(from, to, between = false) {
  const a = ends(from), b = ends(to);
  if (b.l > a.r && !between) {
    const mid = (a.r + b.l) / 2;
    return a.y === b.y
      ? { steps: [["M", a.r, a.y], ["L", b.l, b.y]], x: mid, y: a.y - 14 }
      : { steps: [["M", a.r, a.y], ["C", mid, a.y, mid, b.y, b.l, b.y]], x: mid, y: (a.y + b.y) / 2 - 10 };
  }
  if (Math.abs(a.x - b.x) < CELL.w / 2 && (b.t > a.b || a.t > b.b)) {
    const down = b.t > a.b, y1 = down ? a.b : a.t, y2 = down ? b.t : b.b, mid = (y1 + y2) / 2;
    return { steps: [["M", a.x, y1], ["C", a.x, mid, b.x, mid, b.x, y2]], x: (a.x + b.x) / 2, y: mid };
  }
  const top = Math.min(a.t, b.t) - LIFT, way = b.x < a.x ? -1 : 1, r = Math.min(BEND, Math.abs(b.x - a.x) / 2), k = r * 0.45;
  return { steps: [["M", a.x, a.t], ["L", a.x, top + r], ["C", a.x, top + k, a.x + way * (r - k), top, a.x + way * r, top], ["L", b.x - way * r, top],
    ["C", b.x - way * (r - k), top, b.x, top + k, b.x, top + r], ["L", b.x, b.t]], x: (a.x + b.x) / 2, y: top };
}

// Every wire that can be drawn: { link, steps, x, y }. One with an end that is gone or has no place can't.
export function wires(board, shift = null) {
  const nodes = new Map(board.nodes.map((n) => [n.id, n])), places = new Map(board.nodes.map((n) => [n.id, placeOf(n, shift)]));
  const rows = new Map();
  for (const n of board.nodes) if (cells(n) && !isBox(n)) rows.has(n.y) ? rows.get(n.y).push(n) : rows.set(n.y, [n]);
  return board.links.flatMap((link) => {
    const a = places.get(link.from), b = places.get(link.to);
    if (!a || !b || link.from === link.to) return [];
    const from = nodes.get(link.from), to = nodes.get(link.to);
    const between = !a.box && !b.box && from.y === to.y && (rows.get(from.y) ?? []).some((n) => n.x > from.x && n.x < to.x && !shift?.ids.has(n.id));
    return [{ link, ...route(a, b, between) }];
  });
}

// The rectangle a way stays in: [left, top, right, bottom].
export function bounds(steps) {
  let l = Infinity, t = Infinity, r = -Infinity, b = -Infinity;
  for (const [, ...v] of steps) for (let i = 0; i < v.length; i += 2) { l = Math.min(l, v[i]); r = Math.max(r, v[i]); t = Math.min(t, v[i + 1]); b = Math.max(b, v[i + 1]); }
  return [l, t, r, b];
}

// Points along a way, close enough to measure to.
export function points(steps) {
  const out = [];
  let x = 0, y = 0;
  for (const [op, ...v] of steps) {
    if (op === "C") for (let i = 1; i <= 12; i++) { const s = i / 12, u = 1 - s; out.push([u * u * u * x + 3 * u * u * s * v[0] + 3 * u * s * s * v[2] + s * s * s * v[4], u * u * u * y + 3 * u * u * s * v[1] + 3 * u * s * s * v[3] + s * s * s * v[5]]); }
    else out.push([v[0], v[1]]);
    [x, y] = v.slice(-2);
  }
  return out;
}

function gap([px, py], [ax, ay], [bx, by]) {
  const dx = bx - ax, dy = by - ay, length = dx * dx + dy * dy;
  const s = length ? Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / length)) : 0;
  return Math.hypot(px - ax - s * dx, py - ay - s * dy);
}

// Whether a point is on a way.
export const onWay = (steps, x, y, scale = 1) => { const way = points(steps); return way.some((p, i) => i > 0 && gap([x, y], way[i - 1], p) <= WIRE_HIT / Math.min(1, scale)); };

// What is at a point: { type: "port" | "part" | "grip" | "box" | "wire", id } or null, the nearest to the
// eye first. A box answers on its heading and its edge, so a press inside it still pans.
//   showPort: the ids whose wire handle shows. scale: the view's, so a wire is as easy to hit from afar.
export function hit(board, x, y, { showPort = new Set(), scale = 1, drawn = wires(board) } = {}) {
  const near = 1 / Math.min(1, scale), placed = board.nodes.flatMap((n) => { const p = placeOf(n); return p ? [{ n, p }] : []; });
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
