// FORK(astrolabe-studio): where a board draws, in board pixels: parts, boxes, the way a wire takes, what
// is under the pointer, and the view that shows it all. Pure, tested with board.js.

import { FINE, cells, isBox, nudge, wireLook } from "./core-board.js";

export const CELL = { w: 150, h: 156 };
// A part's middle inside its cell, half its picture, and how far a wire ends from it.
export const PART = { x: 75, y: 62, half: 29, wire: 36, ring: 39, below: 82 };
const EDGE = 4, TOP = 34; // a box's edge inside its cells
export const BOX_HEAD = 44;
const PORT = 13, WIRE_HIT = 10; // how near a press must be
const LIFT = 36, BEND = 16; // a wire that goes back runs this far over the parts, with corners this round
const LANE = 10; // and each further one over the same parts this much higher
const FAN = 11, FAN_MOST = 28; // wires on one side of a part end this far apart, and this far from its middle at most
export const STEP = { x: CELL.w / FINE, y: CELL.h / FINE }; // a quarter cell
const TOUCH = 3; // two parts in one cell, one above the other, may overlap by this much at the edge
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

// Where wires meet a place, side by side.
const ends = (p) => (p.box
  ? { l: p.x, r: p.x + p.w, t: p.y, b: p.y + p.h, x: p.x + p.w / 2, y: p.y + p.h / 2 }
  : { l: p.x - PART.wire, r: p.x + PART.wire, t: p.y - PART.wire, b: p.y + PART.below, x: p.x, y: p.y });

// How far a drag of (dx, dy) board pixels moves a part, in quarter cells. Whole cells pull a little, so a rough
// drop still lands tidy; `whole`: only they count, as for a box.
export function snap(node, dx, dy, whole = false) {
  const off = nudge(node), one = (at, moved) => { const to = at + moved, cell = Math.round(to / FINE) * FINE; return (whole || Math.abs(to - cell) < PULL ? cell : Math.round(to)) - at + 0; };
  return whole ? [Math.round(dx / CELL.w) * FINE + 0, Math.round(dy / CELL.h) * FINE + 0] : [one(off.x, dx / STEP.x), one(off.y, dy / STEP.y)];
}

// Which sides a wire leaves and arrives by: ahead, up or down, or over the top. `between`: something sits on
// the straight line.
function sides(a, b, between) {
  if (b.l > a.r && !between) return ["r", "l"];
  if (Math.abs(a.x - b.x) < CELL.w / 2 && (b.t > a.b - TOUCH || a.t > b.b - TOUCH)) return b.t > a.t ? ["b", "t"] : ["t", "b"];
  return ["t", "t"];
}

// The point on a place's side, `off` from its middle. A part is round, so off its middle a wire ends further in.
function port(place, e, side, off) {
  const dip = place.box || side === "b" ? 0 : PART.wire - Math.sqrt(PART.wire ** 2 - Math.min(Math.abs(off), PART.wire) ** 2);
  return side === "l" ? [e.l + dip, e.y + off] : side === "r" ? [e.r - dip, e.y + off] : side === "t" ? [e.x + off, e.t + dip] : [e.x + off, e.b];
}

// A way along right angles with round corners, as steps.
function corners(pts) {
  const way = pts.filter((p, i) => i === 0 || Math.hypot(p[0] - pts[i - 1][0], p[1] - pts[i - 1][1]) > 0.5), out = [["M", ...way[0]]];
  for (let i = 1; i < way.length - 1; i++) {
    const [a, b, c] = [way[i - 1], way[i], way[i + 1]], one = Math.hypot(b[0] - a[0], b[1] - a[1]), two = Math.hypot(c[0] - b[0], c[1] - b[1]), r = Math.min(BEND, one / 2, two / 2);
    const on = (p, length, by) => [b[0] + ((p[0] - b[0]) / length) * by, b[1] + ((p[1] - b[1]) / length) * by];
    out.push(["L", ...on(a, one, r)], ["C", ...on(a, one, r * 0.45), ...on(c, two, r * 0.45), ...on(c, two, r)]);
  }
  return [...out, ["L", ...way[way.length - 1]]];
}

// The way from one place to another: steps ["M"|"L", x, y] and ["C", x1, y1, x2, y2, x, y], where its words go,
// and its middle, which a hand can pull to bend it (`axis`: which way).
//   between: see sides. shape, bend: board.js wireLook. from, to: how far off the middle of its side each end
//   sits. lift: how far over the parts it runs when it goes back.
export function route(p, q, { between = false, shape = "curved", bend = 0, from = 0, to = 0, lift = LIFT } = {}) {
  const a = ends(p), b = ends(q), [out, into] = sides(a, b, between), [x1, y1] = port(p, a, out, from), [x2, y2] = port(q, b, into, to);
  const mx = (x1 + x2) / 2, my = (y1 + y2) / 2;
  if (out === "t" && into === "t") {
    const top = Math.min(a.t, b.t) - lift + bend * STEP.y;
    return { steps: corners([[x1, y1], [x1, top], [x2, top], [x2, y2]]), x: mx, y: top, mid: [mx, top], axis: "y" };
  }
  const flat = out === "r";
  if (shape === "elbow") {
    const at = (flat ? mx : my) + bend * (flat ? STEP.x : STEP.y);
    const steps = corners(flat ? [[x1, y1], [at, y1], [at, y2], [x2, y2]] : [[x1, y1], [x1, at], [x2, at], [x2, y2]]);
    return flat ? { steps, x: at, y: y1 === y2 ? y1 - 14 : my, mid: [at, my], axis: "x" } : { steps, x: mx, y: at, mid: [mx, at], axis: "y" };
  }
  const mid = flat ? [mx, my + bend * STEP.y] : [mx + bend * STEP.x, my], [cx, cy] = mid, axis = flat ? "y" : "x";
  const words = { x: cx, y: flat ? cy - (y1 === y2 ? 14 : 10) : cy, mid, axis };
  if (shape === "straight" || (flat && y1 === y2 && !bend)) return { steps: [["M", x1, y1], ...(bend ? [["L", cx, cy]] : []), ["L", x2, y2]], ...words };
  if (!bend) return { steps: [["M", x1, y1], flat ? ["C", cx, y1, cx, y2, x2, y2] : ["C", x1, cy, x2, cy, x2, y2]], ...words };
  // Through the bend, level there with the line between the ends.
  const ux = (x2 - x1) / 5, uy = (y2 - y1) / 5, half = (from, to) => (from + to) / 2;
  return { steps: [["M", x1, y1], ["C", ...(flat ? [half(x1, cx), y1] : [x1, half(y1, cy)]), cx - ux, cy - uy, cx, cy], ["C", cx + ux, cy + uy, ...(flat ? [half(cx, x2), y2] : [x2, half(cy, y2)]), x2, y2]], ...words };
}

// Every wire that can be drawn: { link, look, steps, x, y, mid, axis }. One with an end that is gone or has no
// place can't. Wires on one side of a part each end on their own point, in the order of where they go.
export function wires(board, shift = null) {
  const nodes = new Map(board.nodes.map((n) => [n.id, n])), places = new Map(board.nodes.map((n) => [n.id, placeOf(n, shift)]));
  const rows = new Map();
  for (const n of board.nodes) if (cells(n) && !isBox(n)) rows.has(n.y) ? rows.get(n.y).push(n) : rows.set(n.y, [n]);
  const faces = new Map(), over = new Map();
  const drawn = board.links.flatMap((link) => {
    const a = places.get(link.from), b = places.get(link.to);
    if (!a || !b || link.from === link.to) return [];
    const from = nodes.get(link.from), to = nodes.get(link.to);
    const between = !a.box && !b.box && from.y === to.y && (rows.get(from.y) ?? []).some((n) => n.x > from.x && n.x < to.x && !shift?.ids.has(n.id));
    const w = { link, a, b, between, from: 0, to: 0, lift: LIFT }, [out, into] = sides(ends(a), ends(b), between);
    for (const [end, id, side, place, other] of [["from", link.from, out, a, b], ["to", link.to, into, b, a]]) {
      const key = `${side} ${id}`;
      if (!faces.has(key)) faces.set(key, { place, side, list: [] });
      const upright = side === "l" || side === "r", me = ends(place), it = ends(other);
      faces.get(key).list.push({ w, end, want: upright ? it.y - me.y : it.x - me.x });
    }
    if (out === "t" && into === "t") { const key = Math.min(ends(a).t, ends(b).t); over.set(key, [...(over.get(key) ?? []), w]); }
    return [w];
  });
  for (const { place, side, list } of faces.values()) {
    const upright = side === "l" || side === "r", most = place.box ? (upright ? place.h : place.w) / 2 - BOX_HEAD : FAN_MOST;
    list.sort((p, q) => p.want - q.want);
    const gap = list.length > 1 ? Math.min(FAN, (2 * most) / (list.length - 1)) : 0;
    // A box's side is long: each wire ends level with the part it comes from, pushed apart where two would meet.
    const at = place.box && upright ? list.map((e) => Math.max(-most, Math.min(most, e.want))) : list.map((_e, i) => (i - (list.length - 1) / 2) * gap);
    for (let i = 1; i < at.length; i++) at[i] = Math.max(at[i], at[i - 1] + gap);
    for (let i = at.length - 1; i >= 0; i--) at[i] = Math.min(at[i], most - (at.length - 1 - i) * gap);
    list.forEach((e, i) => { e.w[e.end] = at[i]; });
  }
  // Wires over the same parts each run in their own lane, the shortest nearest.
  for (const list of over.values()) list.sort((p, q) => Math.abs(p.a.x - p.b.x) - Math.abs(q.a.x - q.b.x)).forEach((w, i) => { w.lift = LIFT + Math.min(i, 4) * LANE; });
  return drawn.map(({ link, a, b, between, from, to, lift }) => { const look = wireLook(link); return { link, look, ...route(a, b, { between, shape: look.route, bend: look.bend, from, to, lift }) }; });
}

// What a hand can pull on a picked wire: its two ends and its middle, [x, y] each.
export const knobsOf = (w) => ({ from: w.steps[0].slice(-2), mid: w.mid, to: w.steps[w.steps.length - 1].slice(-2) });

// The bend a wire takes when its middle is pulled by (dx, dy) board pixels.
export const bendBy = (w, dx, dy, most) => Math.max(-most, Math.min(most, w.look.bend + Math.round(w.axis === "x" ? dx / STEP.x : dy / STEP.y))) + 0;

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
