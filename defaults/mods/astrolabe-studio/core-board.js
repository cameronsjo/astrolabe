// FORK(astrolabe-studio): Studio's shared core, the board's rules. Both Studios run this file: Astrolabe's pane
// as it is, and Cadence Studio's page from a copy that its checks hold to one commit of this one. So a rule is
// changed here and nowhere else, and scripts/fork/studio-core-cases.json says what each must answer.
//
// Pure and on its own: no import, no drawing, no names of parts. `export const` and `export function` at the
// start of a line are the only exports, because the page's build turns this file into a plain script.
//
// A board: { nodes, links, statuses, ... }, each node { id, kind, label, state, x, y, w?, h?, dx?, dy?, now?,
// note?, ref? } on a grid of cells, each link { id, from, to, verb?, label?, line?, ends?, route?, bend? }. A node over
// more than one cell is a box around what sits in its cells. dx, dy: a part's shift in quarter cells.
// An edit never changes a board in place. It gives { board }, with the same board when nothing moved, or
// { error: "code", ... } when it can't be done.

export const LIMITS = { nodes: 300, links: 600, questions: 50, statuses: 12, span: 12, coordinate: 10000, title: 120, label: 120, words: 80, note: 2000, ref: 500, now: 60, bend: 8 };
export const FINE = 4; // quarter cells in a cell
export const STATES = [["idle", "Idle"], ["running", "Running"], ["waiting", "Waiting on you"], ["blocked", "Blocked"], ["done", "Done"]];
export const VERBS = [["hands-to", "hands to"], ["calls", "calls"], ["blocks", "blocks"], ["waits-for", "waits for"]];
export const LINES = [["solid", "Solid"], ["dashed", "Dashed"], ["dotted", "Dotted"]];
export const ENDS = [["end", "One arrow"], ["both", "Both ways"], ["none", "No arrows"]];
export const ROUTES = [["curved", "Curved"], ["straight", "Straight"], ["elbow", "Right angles"]];

// Two parts in one cell don't touch when they are shifted this many quarter cells apart, down or across.
const CARD_TALL = 3, CARD_WIDE = 4;
const NEAR = 4; // how many cells away a blocked drop may land
const PASTE_RINGS = 40;

const ID = /^[A-Za-z0-9_-]{1,64}$/;
export const isId = (v) => typeof v === "string" && ID.test(v);
export const isObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);

// ---- text ----

// The order of Unicode code points, as Python sorts text.
export function byCodePoint(a, b) {
  for (let i = 0, j = 0; ;) {
    if (i >= a.length || j >= b.length) return (i < a.length) - (j < b.length);
    const x = a.codePointAt(i), y = b.codePointAt(j);
    if (x !== y) return x < y ? -1 : 1;
    i += x > 0xffff ? 2 : 1; j += y > 0xffff ? 2 : 1;
  }
}

// A board's JSON: keys sorted, two spaces, everything past "~" escaped, no newline at the end.
// The same bytes as Python's json.dumps(value, sort_keys=True, indent=2, ensure_ascii=True).
export function canonical(value, indent = "") {
  const inner = `${indent}  `;
  if (typeof value === "string") return JSON.stringify(value).replace(/[\u007f-\uffff]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
  if (Array.isArray(value)) return value.length ? `[\n${value.map((v) => inner + canonical(v, inner)).join(",\n")}\n${indent}]` : "[]";
  if (isObject(value)) {
    const keys = Object.keys(value).filter((k) => value[k] !== undefined).sort(byCodePoint);
    return keys.length ? `{\n${keys.map((k) => `${inner}${canonical(k)}: ${canonical(value[k], inner)}`).join(",\n")}\n${indent}}` : "{}";
  }
  return JSON.stringify(value ?? null);
}

// ---- the grid ----

export const isCell = (v) => Number.isInteger(v) && Math.abs(v) <= LIMITS.coordinate;
const isSpan = (v) => Number.isInteger(v) && v >= 1 && v <= LIMITS.span;
const isShift = (v) => Number.isInteger(v) && Math.abs(v) <= FINE / 2;
const isBend = (v) => Number.isInteger(v) && Math.abs(v) <= LIMITS.bend;
export const span = (v) => (isSpan(v) ? v : 1);
// The cells a node covers, or null when it has no place.
export const cells = (n) => (isCell(n.x) && isCell(n.y) ? { x: n.x, y: n.y, w: span(n.w), h: span(n.h) } : null);
export const isBox = (n) => span(n.w) * span(n.h) > 1;
// How far a part sits from its cell's middle, in quarter cells. A box is always on whole cells.
export const nudge = (n) => (isBox(n) ? { x: 0, y: 0 } : { x: isShift(n.dx) ? n.dx : 0, y: isShift(n.dy) ? n.dy : 0 });
const known = (list, v, usual) => (list.some((l) => l[0] === v) ? v : usual);
// How a wire is drawn, whatever its record says. line: null when what it does decides.
export const wireLook = (link) => ({ line: known(LINES, link.line, null), ends: known(ENDS, link.ends, "end"), route: known(ROUTES, link.route, "curved"), bend: isBend(link.bend) ? link.bend : 0 });

const area = (r) => r.w * r.h;
const covers = (c, n) => n.x >= c.x && n.y >= c.y && n.x + n.w <= c.x + c.w && n.y + n.h <= c.y + c.h;
const meet = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
const sameCells = (a, b) => a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;
const isInside = (n, box) => n.id !== box.id && area(n) < area(box) && covers(box, n);
// A place in quarter cells as { cell, shift }.
export function fromQuarters(q) {
  const cell = Math.round(q / FINE) + 0;
  return { cell, shift: q - cell * FINE + 0 };
}

// A node's cells with its shift, or null.
function spotOf(n) {
  const c = cells(n), off = c && nudge(n);
  return c && { id: n.id, ...c, dx: off.x, dy: off.y };
}
// Two nodes can't cover exactly the same cells: a box is a frame, so a part may sit in its corner cell. Two
// parts shifted far enough apart in one cell don't touch.
const clashes = (a, b) => sameCells(a, b) && !(area(a) === 1 && (Math.abs(a.dy - b.dy) >= CARD_TALL || Math.abs(a.dx - b.dx) >= CARD_WIDE));

// Two boxes that share cells without one being inside the other.
const crosses = (a, b) => area(a) > 1 && area(b) > 1 && meet(a, b) && !covers(a, b) && !covers(b, a);

// Which box each node sits in (the smallest that covers it), what each box holds in reading order, and the
// boxes that cut across each other: { rects, parent, contains, crossing }, crossing a list of [id, id].
export function nesting(nodes) {
  const rects = new Map();
  for (const n of nodes) { const c = cells(n); if (c && !rects.has(n.id)) rects.set(n.id, { id: n.id, ...c }); }
  const all = [...rects.values()], boxes = all.filter((r) => area(r) > 1).sort((a, b) => area(a) - area(b) || byCodePoint(a.id, b.id));
  const parent = new Map(), contains = new Map(), crossing = [];
  for (const n of [...all].sort((a, b) => a.y - b.y || a.x - b.x || byCodePoint(a.id, b.id))) {
    const box = boxes.find((b) => isInside(n, b));
    if (!box) continue;
    parent.set(n.id, box.id);
    if (!contains.has(box.id)) contains.set(box.id, []);
    contains.get(box.id).push(n.id);
  }
  boxes.forEach((a, i) => { for (const b of boxes.slice(i + 1)) if (crosses(a, b)) crossing.push([a.id, b.id]); });
  return { rects, parent, contains, crossing };
}

// Every node inside a box, boxes in it included.
export function within(board, id) {
  const node = board.nodes.find((n) => n.id === id), box = node && cells(node);
  if (!box || area(box) === 1) return [];
  return board.nodes.filter((n) => { const c = cells(n); return c && isInside({ id: n.id, ...c }, { id, ...box }); }).map((n) => n.id);
}

export const partAt = (board, x, y) => board.nodes.find((n) => !isBox(n) && n.x === x && n.y === y) ?? null;

// The empty cell closest to (x, y): to the right first, then the left, then below and above. A box doesn't fill its cells.
export function freeCell(board, x, y) {
  const keep = (v) => Math.max(-LIMITS.coordinate, Math.min(LIMITS.coordinate, Math.round(v) || 0)), cx = keep(x), cy = keep(y);
  const taken = new Set(board.nodes.filter((n) => !isBox(n)).map((n) => `${n.x},${n.y}`));
  for (let r = 0; ; r++) for (let dy = 0; dy <= r; dy++) {
    for (const [tx, ty] of [[cx + r - dy, cy + dy], [cx + r - dy, cy - dy], [cx - r + dy, cy + dy], [cx - r + dy, cy - dy]]) if (isCell(tx) && isCell(ty) && !taken.has(`${tx},${ty}`)) return { x: tx, y: ty };
  }
}

// ---- moving ----

// Whether the changed nodes (`changed`: their ids) can be where they are in `after`: null, or why not. Two that were in
// each other's way before don't count, nor two that are both new, so a board that came that way can still be edited.
export function check(before, after, changed) {
  const was = new Map(before.filter((n) => changed.has(n.id)).map((n) => [n.id, spotOf(n)])), old = (o) => (changed.has(o.id) ? was.get(o.id) ?? null : o);
  const spots = after.filter((n) => !changed.has(n.id)).flatMap((n) => spotOf(n) ?? []);
  let cut = null;
  for (const n of after) {
    const spot = changed.has(n.id) && spotOf(n);
    if (!spot) continue;
    const mine = old(spot), already = (test, o) => { const then = old(o); return then && mine ? test(then, mine) : then === mine; };
    if (spots.some((o) => clashes(o, spot) && !already(clashes, o))) return { error: "occupied-cell", x: spot.x, y: spot.y };
    if (spots.some((o) => crosses(o, spot) && !already(crosses, o))) cut = { error: "partial-overlap" };
    spots.push(spot);
  }
  return cut;
}

// Puts nodes at places in quarter cells: `places` is id → { x, y, w?, h? }, w and h in cells for a box that also
// changes size. `keep`: a node that would end up in another box, or out of its own, is refused too.
export function land(board, places, { keep = false } = {}) {
  const changed = new Map();
  for (const n of board.nodes) {
    const to = places.get(n.id);
    if (!to || !cells(n)) continue;
    const x = fromQuarters(to.x), y = fromQuarters(to.y), off = nudge(n), next = { x: x.cell, y: y.cell };
    if (!isCell(next.x) || !isCell(next.y)) return { error: "bad-coordinate" };
    // A shift or a size is written only where it changes.
    if (!isBox(n)) { if (x.shift !== off.x) next.dx = x.shift; if (y.shift !== off.y) next.dy = y.shift; }
    else if (to.w && to.h) {
      if (!isSpan(to.w) || !isSpan(to.h)) return { error: "bad-size" };
      if (to.w !== span(n.w)) next.w = to.w;
      if (to.h !== span(n.h)) next.h = to.h;
    }
    if (Object.keys(next).some((k) => n[k] !== next[k])) changed.set(n.id, { ...n, ...next });
  }
  if (!changed.size) return { board };
  const nodes = board.nodes.map((n) => changed.get(n.id) ?? n), why = check(board.nodes, nodes, changed);
  if (why) return why;
  if (keep) {
    const was = nesting(board.nodes).parent, now = nesting(nodes).parent;
    if (nodes.some((n) => was.get(n.id) !== now.get(n.id))) return { error: "no-room" };
  }
  return { board: { ...board, nodes } };
}

const quarters = (n) => { const off = nudge(n); return { x: n.x * FINE + off.x, y: n.y * FINE + off.y }; };
const whole = (v) => Math.round(v / FINE) * FINE;

// Moves nodes, each by its own [x, y] in quarter cells (`by`: id → [x, y]). A box takes everything in it along, on whole cells.
export function shift(board, by) {
  const { rects } = nesting(board.nodes), all = new Map();
  // The largest first, so a part in a moving box goes with the box whatever its own shift says.
  const roots = [...by].filter(([id]) => rects.has(id)).sort(([a], [b]) => area(rects.get(b)) - area(rects.get(a)) || byCodePoint(a, b));
  for (const [id, [x, y]] of roots) {
    if (all.has(id)) continue;
    const me = rects.get(id);
    if (area(me) === 1) { all.set(id, [x, y]); continue; }
    const step = [whole(x), whole(y)];
    all.set(id, step);
    for (const r of rects.values()) if (isInside(r, me)) all.set(r.id, step);
  }
  const places = new Map();
  for (const n of board.nodes) if (all.has(n.id) && !places.has(n.id)) { const at = quarters(n), [x, y] = all.get(n.id); places.set(n.id, { x: at.x + x, y: at.y + y }); }
  return land(board, places);
}

// The first of the places around that works, the nearest first and below and to the right first, up to NEAR cells away.
// `step`: how far apart they are, in quarter cells. `first`: what to answer when none does.
function nearest(first, step, attempt) {
  if (!["occupied-cell", "partial-overlap", "no-room"].includes(first.error)) return first;
  const far = NEAR * FINE, tries = [];
  for (let x = -far; x <= far; x += step) for (let y = -far; y <= far; y += step) if (x || y) tries.push([x, y]);
  tries.sort((a, b) => a[0] * a[0] + a[1] * a[1] - b[0] * b[0] - b[1] * b[1] || b[1] - a[1] || b[0] - a[0]);
  for (const [x, y] of tries) { const made = attempt(x, y); if (made && !made.error) return made; }
  return first;
}

// Moves nodes together by quarter cells. One box among them puts them all on whole cells, so they keep their
// places beside it. `near`: dropped on something, they go to the nearest clear place in the same boxes.
export function moveAll(board, ids, qx, qy, { near = false } = {}) {
  const on = new Set(ids), group = board.nodes.filter((n) => on.has(n.id) && cells(n)), boxed = group.some(isBox);
  const [x, y] = boxed ? [whole(qx), whole(qy)] : [qx, qy], go = (dx, dy) => shift(board, new Map(group.map((n) => [n.id, [x + dx, y + dy]])));
  const first = go(0, 0);
  if (!near || first.error !== "occupied-cell") return first;
  const boxes = board.nodes.filter((n) => !on.has(n.id) && cells(n) && isBox(n)).map((n) => ({ id: n.id, ...cells(n) })).sort((a, b) => area(a) - area(b) || byCodePoint(a.id, b.id));
  // The box each part was let go in, by the cell it would have.
  const home = (n, dx, dy) => { const at = quarters(n), cell = { x: fromQuarters(at.x + x + dx).cell, y: fromQuarters(at.y + y + dy).cell, w: 1, h: 1 }; return boxes.find((b) => covers(b, cell))?.id; };
  const homes = group.map((n) => home(n, 0, 0));
  return nearest(first, boxed ? FINE : 1, (dx, dy) => (group.every((n, i) => home(n, dx, dy) === homes[i]) ? go(dx, dy) : null));
}

// Puts every node named in `places` (see land) there and keeps each in its box. `near`: a plan that doesn't fit
// moves as a whole to the nearest place where it does.
export function placeAll(board, places, { near = false } = {}) {
  const at = (dx, dy) => land(board, new Map([...places].map(([id, p]) => [id, { ...p, x: p.x + dx, y: p.y + dy }])), { keep: true }), first = at(0, 0);
  return near && first.error ? nearest(first, FINE, at) : first;
}

// Tidies the picked nodes, or with `ids` null the whole board. `plan(nodes)` says where they go, counted from its own
// corner (core-tidy.js planTidy): { w, h, spots }. What is picked stays around its own middle, and in its own box when
// the picked ones sit in several; a whole board keeps its top left corner. One box without room doesn't hold up the rest.
// { error: "apart" } when no two of the picked ones sit together.
export function tidyUp(board, ids, plan) {
  const on = ids && new Set([...ids].flatMap((id) => [id, ...within(board, id)])), { parent } = nesting(board.nodes), hold = (id) => id !== undefined && (!on || on.has(id));
  const groups = new Map();
  let made = null, refused = null;
  for (const n of board.nodes) {
    if (!cells(n) || !hold(n.id)) continue;
    let top = n.id;
    while (hold(parent.get(top))) top = parent.get(top);
    const host = parent.get(top) ?? null;
    if (!groups.has(host)) groups.set(host, []);
    groups.get(host).push({ id: n.id, ...quarters(n), w: span(n.w), h: span(n.h), box: isBox(n), inside: top === n.id ? null : parent.get(n.id), name: Array.from(String(n.label ?? "")).length });
  }
  for (const nodes of groups.values()) {
    if (nodes.length < 2) continue;
    const to = plan(nodes), top = nodes.filter((n) => n.inside === null);
    const [x, y] = [["x", "w"], ["y", "h"]].map(([axis, size]) => {
      const lo = Math.min(...top.map((n) => n[axis])), hi = Math.max(...top.map((n) => n[axis] + n[size] * FINE));
      return on && top.length > 1 ? Math.round((lo + hi - to[size]) / (2 * FINE)) * FINE : Math.floor(lo / FINE) * FINE;
    });
    const put = placeAll(made ?? board, new Map([...to.spots].map(([id, p]) => [id, { ...p, x: x + p.x, y: y + p.y }])), { near: on !== null });
    if (put.error) refused ??= put; else made = put.board;
  }
  if (refused && (made ?? board) === board) return refused;
  return made || groups.size < 2 ? { board: made ?? board } : { error: "apart" };
}

// Lines nodes up. "row", "column": in one line, none on another, the first staying. "across", "down": equal
// gaps, the outermost staying. "center-x", "center-y": their middles above each other, or side by side.
// "inside": in the middle of the box that holds them, or for one box, what it holds in the middle of it.
export function arrange(board, ids, how) {
  const { rects, parent, contains } = nesting(board.nodes), nodes = new Map(board.nodes.map((n) => [n.id, n]));
  let picked = [...new Set(ids)].filter((id) => rects.has(id)), host = null;
  if (how === "inside" && picked.length === 1 && contains.has(picked[0])) { host = picked[0]; picked = contains.get(host); }
  // A part whose box is picked too goes with the box.
  const items = picked.filter((id) => !picked.some((o) => isInside(rects.get(id), rects.get(o)))).map((id) => { const r = rects.get(id), q = quarters(nodes.get(id)); return { id, at: [q.x, q.y], size: [r.w * FINE, r.h * FINE] }; });
  const big = (it) => it.size[0] * it.size[1] > FINE * FINE;
  if (how === "inside") {
    host ??= items.length ? parent.get(items[0].id) ?? null : null;
    if (host === null || items.some((it) => parent.get(it.id) !== host)) return { board };
    const room = rects.get(host), unit = items.some(big) ? FINE : 1;
    const by = [[room.x, room.w], [room.y, room.h]].map(([from, wide], m) => {
      const lo = Math.min(...items.map((it) => it.at[m])), hi = Math.max(...items.map((it) => it.at[m] + it.size[m]));
      return Math.floor(((from + wide / 2) * FINE - (lo + hi) / 2) / unit) * unit;
    });
    return shift(board, new Map(items.map((it) => [it.id, by])));
  }
  const by = new Map();
  if (how === "center-x" || how === "center-y") {
    if (items.length < 2) return { board };
    const m = how === "center-x" ? 0 : 1, side = 1 - m, most = items.reduce((a, b) => (b.size[0] * b.size[1] > a.size[0] * a.size[1] ? b : a));
    const lo = Math.min(...items.map((it) => it.at[m])), hi = Math.max(...items.map((it) => it.at[m] + it.size[m]));
    // Around the largest box, which stays, or else around the middle of them all.
    const line = big(most) ? most.at[m] + most.size[m] / 2 : Math.floor((lo + hi) / 2);
    let end = -Infinity, pushed = 0;
    for (const it of [...items].sort((a, b) => a.at[side] - b.at[side] || a.at[m] - b.at[m] || byCodePoint(a.id, b.id))) {
      const unit = big(it) ? FINE : 1, d = [0, 0];
      d[m] = Math.round((line - it.size[m] / 2 - it.at[m]) / unit) * unit;
      d[side] = Math.max(0, Math.ceil((end - it.at[side]) / unit) * unit);
      end = it.at[side] + d[side] + it.size[side];
      pushed = Math.max(pushed, d[side]);
      by.set(it.id, d);
    }
    // Half of the push goes the other way, so the group stays about where it was.
    const back = whole(pushed / 2);
    for (const d of by.values()) d[side] -= back;
    return shift(board, by);
  }
  const line = how === "row" || how === "column", m = how === "row" || how === "across" ? 0 : 1, side = 1 - m;
  if (!line && how !== "across" && how !== "down") return { error: "bad-field" };
  if (items.length < (line ? 2 : 3)) return { board };
  items.sort((a, b) => a.at[m] - b.at[m] || a.at[side] - b.at[side] || byCodePoint(a.id, b.id));
  const put = (it, along, across) => { const d = [0, 0]; d[m] = along - it.at[m]; d[side] = across - it.at[side]; by.set(it.id, d); };
  let next = items[0].at[m];
  if (line) for (const it of items) { const along = Math.max(it.at[m], next); put(it, along, items[0].at[side]); next = along + it.size[m]; }
  else {
    const last = items[items.length - 1], gap = Math.max(0, (last.at[m] - next - items.slice(0, -1).reduce((n, it) => n + it.size[m], 0)) / (items.length - 1));
    items.forEach((it, i) => { if (i < items.length - 1 || gap === 0) put(it, Math.round(next), it.at[side]); next += it.size[m] + gap; });
  }
  return shift(board, by);
}

// A node over w by h cells.
export function resize(board, id, w, h) {
  if (!isSpan(w) || !isSpan(h)) return { error: "bad-size" };
  const node = board.nodes.find((n) => n.id === id);
  if (!node) return { error: "not-found" };
  if (span(node.w) === w && span(node.h) === h) return { board };
  const nodes = board.nodes.map((n) => (n === node ? { ...n, w, h } : n));
  return check(board.nodes, nodes, new Set([id])) ?? { board: { ...board, nodes } };
}

// ---- parts on the clipboard ----

const CLIP = "cadence-studio-parts", CLIP_MOST = 8e6, KIND = /^[a-z][a-z0-9-]{0,40}$/;
const isText = (v, max) => typeof v === "string" && v.length <= max * 2 && Array.from(v).length <= max;
const oneOf = (list) => (v) => list.some((l) => l[0] === v);
// The fields that travel, and what each may hold.
const NODE = { kind: (v) => typeof v === "string" && KIND.test(v), label: (v) => isText(v, LIMITS.label) && v !== "", state: (v) => typeof v === "string", x: isCell, y: isCell, w: isSpan, h: isSpan, dx: isShift, dy: isShift, now: (v) => isText(v, LIMITS.now), note: (v) => isText(v, LIMITS.note), ref: (v) => isText(v, LIMITS.ref) };
const LINK = { from: (v) => typeof v === "string", to: (v) => typeof v === "string", verb: oneOf(VERBS), label: (v) => isText(v, LIMITS.words), line: oneOf(LINES), ends: oneOf(ENDS), route: oneOf(ROUTES), bend: isBend };
const only = (fields, raw, ok = () => true) => Object.fromEntries(Object.keys(fields).filter((k) => Object.hasOwn(raw, k) && raw[k] !== undefined && ok(fields[k], raw[k])).map((k) => [k, raw[k]]));

// The nodes with what their boxes hold and the wires between them, as text: { text, ids }. { error: "cannot-copy",
// count } when pasting wouldn't bring that many of them back, so that cutting never loses a part; no count when it is
// too much for one paste.
export function copyParts(board, ids, { kinds = null } = {}) {
  const take = new Set(ids.flatMap((id) => [id, ...within(board, id)])), nodes = board.nodes.filter((n) => take.has(n.id) && cells(n));
  if (!nodes.length) return { error: "not-found" };
  const on = new Set(nodes.map((n) => n.id)), links = board.links.filter((l) => on.has(l.from) && on.has(l.to));
  const text = JSON.stringify({ format: CLIP, nodes: nodes.map((n) => ({ id: n.id, data: only(NODE, n) })), links: links.map((l) => ({ data: only(LINK, l) })) });
  if (nodes.length > LIMITS.nodes || links.length > LIMITS.links || text.length > CLIP_MOST) return { error: "cannot-copy" };
  const back = readParts(text, { kinds }), same = (was, now) => now && Object.keys(only(NODE, was)).every((k) => now[k] === was[k]);
  const kept = back && new Map(back.nodes.map((n) => [n.id, n.data])), wires = back && new Set(back.links.map((l) => JSON.stringify(l)));
  const lost = back ? nodes.filter((n) => !same(n, kept.get(n.id))).length + links.filter((l) => !wires.has(JSON.stringify(only(LINK, l)))).length : nodes.length + links.length;
  return lost ? { error: "cannot-copy", count: lost } : { text, ids: nodes.map((n) => n.id) };
}

// What copied text holds, which anyone may have written: { nodes: [{ id, data }], links }, or null. Only fields a
// board knows are kept, each checked. A part without a usable name, kind or place is left out, as is a wire
// without both its parts. `kinds`: a set of the kinds this board knows; null takes any.
export function readParts(text, { kinds = null } = {}) {
  if (typeof text !== "string" || text.length > CLIP_MOST || !text.includes(CLIP)) return null;
  let clip;
  try { clip = JSON.parse(text); } catch { return null; }
  if (!isObject(clip) || clip.format !== CLIP || !Array.isArray(clip.nodes) || clip.nodes.length > LIMITS.nodes) return null;
  const wires = Array.isArray(clip.links) ? clip.links : [], seen = new Set(), ok = (test, v) => test(v);
  if (wires.length > LIMITS.links) return null;
  const nodes = clip.nodes.flatMap((n) => {
    if (!isObject(n) || !isObject(n.data) || typeof n.id !== "string" || seen.has(n.id)) return [];
    const data = only(NODE, n.data, ok);
    if (["kind", "label", "x", "y"].some((k) => data[k] === undefined) || (kinds && !kinds.has(data.kind))) return [];
    seen.add(n.id);
    return [{ id: n.id, data: { state: STATES[0][0], ...data } }];
  });
  const links = wires.flatMap((l) => {
    const data = isObject(l) && isObject(l.data) ? only(LINK, l.data, ok) : {};
    if (!seen.has(data.from) || !seen.has(data.to) || data.from === data.to) return [];
    return [data];
  });
  return nodes.length ? { nodes, links } : null;
}

// Copied parts put on the board as new ones: the top left one at cell `at`, else just below where they were, or the
// nearest place where nothing is in the way. `shift` { dx, dy }: one part goes to exactly that cell and shift.
// `newId(list, kind, taken)` gives an id for "nodes" or "links", or null. → { board, ids }, in the text's order.
export function pasteParts(board, text, newId, { at = null, shift: exact = null, kinds = null } = {}) {
  const clip = readParts(text, { kinds });
  if (!clip) return { error: "nothing-to-paste" };
  for (const list of ["nodes", "links"]) if (board[list].length + clip[list].length > LIMITS[list]) return { error: "over-limit", collection: list, count: board[list].length, limit: LIMITS[list] };
  const rects = clip.nodes.map((n) => cells(n.data)), here = board.nodes.flatMap((n) => spotOf(n) ?? []);
  const left = Math.min(...rects.map((r) => r.x)), top = Math.min(...rects.map((r) => r.y)), aim = at ?? { x: left, y: Math.max(...rects.map((r) => r.y + r.h)) };
  // A box with room all around is a clear place too.
  const clear = (dx, dy) => rects.every((r) => { const p = { ...r, x: r.x + dx, y: r.y + dy }; return isCell(p.x) && isCell(p.y) && here.every((o) => !meet(p, o) || (area(o) > area(r) && covers(o, p))); });
  const one = exact && rects.length === 1 && area(rects[0]) === 1 ? { dx: exact.dx, dy: exact.dy } : null;
  let spot = null;
  if (one) {
    if (!isCell(aim.x) || !isCell(aim.y)) return { error: "bad-coordinate" };
    if (here.some((o) => clashes(o, { x: aim.x, y: aim.y, w: 1, h: 1, ...one }))) return { error: "occupied-cell", x: aim.x, y: aim.y };
    spot = [aim.x - left, aim.y - top];
  }
  for (let ring = 0; ring <= PASTE_RINGS && !spot; ring++) {
    const tries = [];
    for (let i = -ring; i <= ring; i++) for (let j = -ring; j <= ring; j++) if (Math.max(Math.abs(i), Math.abs(j)) === ring) tries.push([i, j]);
    tries.sort((a, b) => a[0] * a[0] + a[1] * a[1] - b[0] * b[0] - b[1] * b[1] || b[1] - a[1] || b[0] - a[0]);
    const found = tries.find(([i, j]) => clear(aim.x - left + i, aim.y - top + j));
    if (found) spot = [aim.x - left + found[0], aim.y - top + found[1]];
  }
  if (!spot) return { error: "no-room" };
  const states = new Set([...STATES.map((s) => s[0]), ...board.statuses.map((s) => s.id)]), ids = new Map();
  const fresh = (list, count, kindOf) => { const taken = new Set(board[list].map((v) => v.id)); return Array.from({ length: count }, (_v, i) => { const id = newId(list, kindOf(i), taken); if (id) taken.add(id); return id; }); };
  const nodeIds = fresh("nodes", clip.nodes.length, (i) => clip.nodes[i].data.kind), linkIds = fresh("links", clip.links.length, () => null);
  if ([...nodeIds, ...linkIds].some((id) => !id)) return { error: "id-clash" };
  const nodes = clip.nodes.map(({ id, data }, i) => { ids.set(id, nodeIds[i]); return { id: nodeIds[i], ...data, state: states.has(data.state) ? data.state : STATES[0][0], x: data.x + spot[0], y: data.y + spot[1], ...(one ?? {}) }; });
  const links = clip.links.map((l, i) => ({ id: linkIds[i], ...l, from: ids.get(l.from), to: ids.get(l.to) }));
  return { board: { ...board, nodes: [...board.nodes, ...nodes], links: [...board.links, ...links] }, ids: nodeIds };
}
