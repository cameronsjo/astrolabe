// FORK(astrolabe-studio): Studio's shared core, the way a board's wires take: which side of a part each uses,
// where on that side it ends, how it goes around what is in its way, and where its words sit. Both Studios run
// this file, as they do core-board.js, each with its own sizes: see there for the form it has to keep.
//
// Pure: no import, no drawing, no stored text. A place is what a wire may end on, in pixels:
//   { l, t, r, b, x, y, box, round? }: its edges, the point its sides' middles are level with, whether it is a
//   box, and for a round part its radius, so that a wire off the middle still ends on it.
// `size` is how a screen draws: { step: [x, y] a quarter cell, head: a box's heading, port, margin, tip, corner,
// lane, laneStep, gap: [x, y], room }, each told of where it is used below.
// A way is a list of steps: ["M" | "L", x, y] and ["C", x1, y1, x2, y2, x, y].

const OUT = { l: [-1, 0], r: [1, 0], t: [0, -1], b: [0, 1] }, BACK = { l: "r", r: "l", t: "b", b: "t" };
const level = (side) => side === "l" || side === "r";
const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
const byId = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const holds = (o, i) => o.box && o !== i && o.l <= i.l && o.t <= i.t && o.r >= i.r && o.b >= i.b;
const overlap = (p, q) => p.l <= q.r && p.r >= q.l && p.t <= q.b && p.b >= q.t;

// The middle of a place's side.
export const faceOf = (p, side) => (side === "l" ? [p.l, p.y] : side === "r" ? [p.r, p.y] : side === "t" ? [p.x, p.t] : [p.x, p.b]);

// The sides that face each other. `inner`: the end that is a box a wire reaches from the inside. `gap`: how far
// apart two places must be, across and down, for a wire to run straight between them.
function sidesFor(a, b, [across, down]) {
  if (holds(b, a)) return { from: "r", to: "r", inner: "to" };
  if (holds(a, b)) return { from: "l", to: "l", inner: "from" };
  if (b.l - a.r >= across) return { from: "r", to: "l" };
  if (a.l - b.r >= across) return { from: "l", to: "r" };
  if (b.t - a.b >= down) return { from: "b", to: "t" };
  if (a.t - b.b >= down) return { from: "t", to: "b" };
  return { from: "r", to: "l" };
}

// ---- paths ----

// Points along a way, `count` to each step.
export function along(steps, count = 12) {
  const out = [];
  let [, x, y] = steps[0];
  for (const [op, ...v] of steps.slice(1)) {
    for (let i = 0; i <= count; i++) {
      const s = i / count, u = 1 - s;
      out.push(op === "L" ? [x + (v[0] - x) * s, y + (v[1] - y) * s]
        : [u * u * u * x + 3 * u * u * s * v[0] + 3 * u * s * s * v[2] + s * s * s * v[4], u * u * u * y + 3 * u * u * s * v[1] + 3 * u * s * s * v[3] + s * s * s * v[5]]);
    }
    [x, y] = v.slice(-2);
  }
  return out;
}

// The two points that shape a curve leaving p by one side and reaching q by another.
function pulls(p, out, q, into) {
  const dx = Math.abs(q[0] - p[0]), dy = Math.abs(q[1] - p[1]), k = Math.max(18, (level(out) === level(into) ? (level(out) ? dx : dy) : Math.max(dx, dy)) / 2);
  return [p[0] + OUT[out][0] * k, p[1] + OUT[out][1] * k, q[0] + OUT[into][0] * k, q[1] + OUT[into][1] * k];
}

// A way along right angles, its corners `corner` round.
function corners(pts, corner) {
  const way = pts.filter((p, i) => i === 0 || Math.hypot(p[0] - pts[i - 1][0], p[1] - pts[i - 1][1]) > 0.5), out = [["M", ...way[0]]];
  for (let i = 1; i < way.length - 1; i++) {
    const [a, b, c] = [way[i - 1], way[i], way[i + 1]], one = Math.hypot(b[0] - a[0], b[1] - a[1]), two = Math.hypot(c[0] - b[0], c[1] - b[1]), r = Math.min(corner, one / 2, two / 2);
    const s = [b[0] + ((a[0] - b[0]) / one) * r, b[1] + ((a[1] - b[1]) / one) * r], e = [b[0] + ((c[0] - b[0]) / two) * r, b[1] + ((c[1] - b[1]) / two) * r];
    out.push(["L", ...s], ["C", s[0] + (b[0] - s[0]) * 0.55, s[1] + (b[1] - s[1]) * 0.55, e[0] + (b[0] - e[0]) * 0.55, e[1] + (b[1] - e[1]) * 0.55, ...e]);
  }
  return [...out, ["L", ...way[way.length - 1]]];
}

// The way from p to q: { steps, mid, axis }, mid the point a hand can pull to bend it and axis which way that goes, null for a corner that
// can't bend.
//   shape: core-board.js ROUTES. bend: quarter cells. around: how far out a wire runs that leaves and arrives by the
//   same side, or null.
function wayOf(shape, p, out, q, into, bend, around, size) {
  const flat = level(out) && level(into), half = [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2], turn = (pts) => corners(pts, size.corner);
  // Along right angles by way of x, or of y.
  const byX = (x) => ({ steps: turn([p, [x, p[1]], [x, q[1]], q]), mid: [x, half[1]], axis: "x" });
  const byY = (y) => ({ steps: turn([p, [p[0], y], [q[0], y], q]), mid: [half[0], y], axis: "y" });
  if (out === into && around !== null) {
    const m = level(out) ? 0 : 1, far = OUT[out][m] > 0 ? Math.max(p[m], q[m]) + around : Math.min(p[m], q[m]) - around;
    return m === 0 ? byX(far + bend * size.step[0]) : byY(far + bend * size.step[1]);
  }
  if (shape === "elbow") {
    if (level(out) !== level(into)) { const at = level(out) ? [q[0], p[1]] : [p[0], q[1]]; return { steps: turn([p, at, q]), mid: at, axis: null }; }
    return flat ? byX(half[0] + bend * size.step[0]) : byY(half[1] + bend * size.step[1]);
  }
  const upright = flat || (level(out) && Math.abs(q[0] - p[0]) >= Math.abs(q[1] - p[1])), axis = upright ? "y" : "x", start = ["M", ...p];
  const mid = upright ? [half[0], half[1] + bend * size.step[1]] : [half[0] + bend * size.step[0], half[1]];
  if (shape === "straight") return { steps: [start, ...(bend ? [["L", ...mid]] : []), ["L", ...q]], mid, axis };
  if (!bend) return { steps: [start, ["C", ...pulls(p, out, q, into), ...q]], mid, axis };
  // Through the bend, level there with the line between the ends.
  const length = Math.hypot(q[0] - p[0], q[1] - p[1]) || 1, k = length / 5, ux = ((q[0] - p[0]) / length) * k, uy = ((q[1] - p[1]) / length) * k;
  const first = pulls(p, out, mid, into), last = pulls(mid, out, q, into);
  return { steps: [start, ["C", first[0], first[1], mid[0] - ux, mid[1] - uy, ...mid], ["C", mid[0] + ux, mid[1] + uy, last[2], last[3], ...q]], mid, axis };
}

// The wire that follows the pointer while it is drawn, from a place's side.
export function loose(place, side, to) {
  const p = faceOf(place, side);
  return [["M", ...p], ["C", ...pulls(p, side, to, BACK[side]), ...to]];
}

// ---- wires ----

// How many parts a way runs over, the two it joins left out.
// Plain loops: this is where a large board spends its time.
function crossings(points, parts, a, b) {
  let l = Infinity, t = Infinity, r = -Infinity, m = -Infinity, hit = 0;
  for (const [x, y] of points) { if (x < l) l = x; if (x > r) r = x; if (y < t) t = y; if (y > m) m = y; }
  for (const c of parts) {
    if (c.r < l || c.l > r || c.b < t || c.t > m || c === a || c === b) continue;
    const { l: cl, r: cr, t: ct, b: cb } = c;
    for (const p of points) { const x = p[0]; if (x > cl && x < cr && p[1] > ct && p[1] < cb) { hit++; break; } }
  }
  return hit;
}

// Every wire whose two ends have a place, by id: { steps, mid, axis, words: { x, y, anchor }, start, end, startSide, endSide }.
//   links: { id, from, to, route, bend, words? }, words { w, h } the room its words take. places: id → place.
//   Wires fan out over a side, in the order of where they go. A wire goes around a part in its way, on the side with the
//   fewest to cross. plain: leave that out, and finding room for the words, for a board over the limits.
export function routeWires(links, places, size, plain = false) {
  const parts = [...places.values()].filter((p) => !p.box), wires = [];
  for (const l of links) {
    const a = places.get(l.from), b = places.get(l.to);
    if (!a || !b || a === b) continue;
    const { from, to, inner = null } = sidesFor(a, b, size.gap), w = { id: l.id, a, b, from: l.from, to: l.to, shape: l.route, bend: l.bend, around: null, room: l.words ?? null, out: from, into: to, inner };
    if (!plain && !inner && w.shape !== "straight") {
      const attempt = (out, into, around) => { const steps = wayOf(w.shape, faceOf(a, out), out, faceOf(b, into), into, w.bend, around, size).steps; return crossings(along(steps, 24), parts, a, b); };
      const worst = attempt(from, to, null);
      if (worst) {
        let best = { cost: worst * 1000, out: from, into: to, around: null };
        const other = level(from) ? (a.t > b.t ? "b" : "t") : a.l > b.l ? "r" : "l";
        for (const [out, into] of [...(level(from) ? [["t", "t"], ["b", "b"]] : [["r", "r"], ["l", "l"]]), [from, other]]) {
          const around = out === into ? size.lane : null;
          const cost = attempt(out, into, around) * 1000 + (around === null ? 150 : 0) + (out === "b" || out === "l" ? 60 : 0) + Math.abs(a.t - b.t) / 10;
          if (cost < best.cost) best = { cost, out, into, around };
        }
        Object.assign(w, { out: best.out, into: best.into, around: best.around });
      }
    }
    wires.push(w);
  }
  spread(wires, size);
  lanes(wires, size);
  for (const w of wires) {
    w.way = wayOf(w.shape, w.p, w.leave, w.q, w.reach, w.bend, w.around, size);
    w.points = along(w.way.steps, 24);
    w.span = { l: Infinity, t: Infinity, r: -Infinity, b: -Infinity };
    for (const [x, y] of w.points) { w.span.l = Math.min(w.span.l, x); w.span.r = Math.max(w.span.r, x); w.span.t = Math.min(w.span.t, y); w.span.b = Math.max(w.span.b, y); }
    w.words = wordsAt(w, size);
  }
  if (!plain) clearWords(wires, parts);
  return new Map(wires.map((w) => [w.id, { ...w.way, words: w.words, start: w.p, end: w.q, startSide: w.leave, endSide: w.into }]));
}

// Gives each wire its own end on a side: `port` apart, `margin` from its corners, an arrow head `tip` from the edge.
function spread(wires, size) {
  const faces = new Map();
  for (const w of wires) {
    for (const [end, side, id, part, other] of [["from", w.out, w.from, w.a, w.b], ["to", w.into, w.to, w.b, w.a]]) {
      const inner = w.inner === end, key = JSON.stringify([id, side, inner]);
      if (!faces.has(key)) faces.set(key, { part, side, inner, list: [] });
      faces.get(key).list.push({ w, end, want: level(side) ? other.y : other.x });
    }
  }
  for (const { part, side, inner, list } of faces.values()) {
    const upright = level(side), middle = upright ? part.y : part.x, reach = upright ? Math.min(part.y - part.t, part.b - part.y) : Math.min(part.x - part.l, part.r - part.x);
    const [lo, hi] = part.box ? (upright ? [part.t + size.head + size.margin, part.b - size.margin] : [part.l + size.margin, part.r - size.margin]) : [middle - reach + size.margin, middle + reach - size.margin];
    // A pair wired both ways has the same order on both parts, so its two wires run side by side.
    list.sort((p, q) => p.want - q.want || byId(p.w.id, q.w.id));
    const gap = list.length > 1 ? Math.min(size.port, (hi - lo) / (list.length - 1)) : 0;
    let at;
    if (part.box) {
      // A box's side is long, so each wire ends level with the part it comes from, pushed apart where two would meet.
      at = list.map((e) => clamp(e.want, lo, hi));
      for (let i = 1; i < at.length; i++) at[i] = Math.max(at[i], at[i - 1] + gap);
      for (let i = at.length - 1; i >= 0; i--) at[i] = Math.min(at[i], hi - (at.length - 1 - i) * gap);
    } else at = list.map((_e, k) => (lo + hi) / 2 + (k - (list.length - 1) / 2) * gap);
    list.forEach((e, k) => {
      const off = Math.abs(at[k] - middle), dip = part.round && side !== "b" ? part.round - Math.sqrt(part.round ** 2 - Math.min(off, part.round) ** 2) : 0;
      const away = (e.end === "to" ? size.tip : 0) * (inner ? -1 : 1) - dip, face = faceOf(part, side);
      const p = upright ? [face[0] + OUT[side][0] * away, at[k]] : [at[k], face[1] + OUT[side][1] * away];
      // Inside a box a wire leaves its left face going right, and reaches its right face from the left.
      const way = inner ? BACK[side] : side;
      if (e.end === "from") { e.w.p = p; e.w.leave = way; } else { e.w.q = p; e.w.reach = way; }
    });
  }
}

// Wires that go around the same way each take their own lane, the shortest nearest the parts.
function lanes(wires, size) {
  const over = new Map();
  for (const w of wires) {
    if (w.around === null) continue;
    const { a, b, out } = w, edge = out === "t" ? Math.min(a.t, b.t) : out === "b" ? Math.max(a.b, b.b) : out === "l" ? Math.min(a.l, b.l) : Math.max(a.r, b.r), key = `${out}:${Math.round(edge)}`;
    if (!over.has(key)) over.set(key, []);
    over.get(key).push({ w, span: level(out) ? Math.abs(w.p[1] - w.q[1]) : Math.abs(w.p[0] - w.q[0]) });
  }
  for (const list of over.values()) list.sort((p, q) => p.span - q.span || byId(p.w.id, q.w.id)).forEach((e, i) => { e.w.around = size.lane - (list.length > 1 ? 6 : 0) + Math.min(i, 3) * size.laneStep; });
}

// Words sit on the middle of the line. Between two parts closer than `room` there is no place, so they go above the
// parts, or below them for the lower of two wires.
function wordsAt({ way, around, a, b, p, q, leave }, size) {
  const [x, y] = way.mid;
  if (around !== null) return { x, y, anchor: "middle" };
  if (level(leave) && Math.abs(q[0] - p[0]) < size.room && !a.box && !b.box) return { x, y: p[1] > a.y + 1 ? Math.max(a.b, b.b) + 12 : Math.min(a.t, b.t) - 12, anchor: "middle" };
  if (!level(leave) && Math.abs(p[0] - a.x) > 1) return p[0] < a.x ? { x: x - 8, y, anchor: "end" } : { x: x + 8, y, anchor: "start" };
  return { x, y, anchor: "middle" };
}

const SLIDE = [0.5, 0.57, 0.43, 0.64, 0.36, 0.71, 0.29, 0.78]; // where along a wire its words may sit, best first
// Words in the middle of a line slide along it when another wire, other words or a part is in their place. The most
// crowded choose first, so the ones with room make way.
function clearWords(wires, parts) {
  const taken = [], free = [], roomAt = ({ room }, x, y) => ({ l: x - room.w / 2, r: x + room.w / 2, t: y - room.h / 2, b: y + room.h / 2 });
  const through = (near, room) => near.filter((o) => overlap(o.span, room) && o.points.some(([x, y]) => x > room.l && x < room.r && y > room.t && y < room.b)).length;
  for (const w of wires) {
    if (!w.room || w.words.anchor !== "middle") continue;
    const [x, y] = w.way.mid;
    if (w.around !== null || w.words.x !== x || w.words.y !== y) { taken.push(roomAt(w, w.words.x, w.words.y)); continue; }
    const near = wires.filter((o) => o !== w && overlap(o.span, w.span));
    free.push({ w, near, crowd: through(near, roomAt(w, x, y)) });
  }
  for (const { w, near } of free.sort((p, q) => q.crowd - p.crowd || byId(p.w.id, q.w.id))) {
    let best = null;
    SLIDE.forEach((share, i) => {
      const at = share === 0.5 ? w.way.mid : pointAt(w.points, share), room = roomAt(w, ...at), cost = i + 10 * through(near, room) + 25 * [...taken, ...parts].filter((o) => overlap(o, room)).length;
      if (best === null || cost < best.cost) best = { cost, at, room };
    });
    w.words = { x: best.at[0], y: best.at[1], anchor: "middle" };
    taken.push(best.room);
  }
}

// The point a share of the length along.
function pointAt(points, share) {
  const lengths = [0];
  for (let i = 1; i < points.length; i++) lengths.push(lengths[i - 1] + Math.hypot(points[i][0] - points[i - 1][0], points[i][1] - points[i - 1][1]));
  const want = lengths[lengths.length - 1] * share, k = lengths.findIndex((l) => l >= want);
  if (k <= 0) return points[0];
  const part = (want - lengths[k - 1]) / (lengths[k] - lengths[k - 1] || 1), [a, b] = [points[k - 1], points[k]];
  return [a[0] + (b[0] - a[0]) * part, a[1] + (b[1] - a[1]) * part];
}
