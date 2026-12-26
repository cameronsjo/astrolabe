// FORK(astrolabe-studio): the Studio board, its pure rules: reading and writing a board file, what sits
// where, and the edits. No herdr import, so scripts/fork/astrolabe-studio.test.ts runs it on plain
// values.
//
// A board file is Cadence Studio's own export (schema 1), so a board copied out of its page opens
// here and one drawn here pastes back:
//   { schema, board: { id, title, ask?, archived }, nodes, links, questions, statuses }
//   node: { id, kind, label, state, x, y, w?, h?, dx?, dy?, note?, ref? } on a grid of cells; one over
//   more than one cell is a box around the parts in its cells. dx, dy: a part's shift in quarter cells,
//   -2 to 2. link: { id, from, to, verb?, label?, line?, ends?, route?, bend? }: how a wire is drawn
//   when that isn't the usual way, and its bend in quarter cells.
// Fields this pane doesn't draw are kept as they were read. A board is never changed in place: each
// edit returns a new one, so undo is the old one.

export const STATES = [["idle", "Idle"], ["running", "Running"], ["waiting", "Waiting on you"], ["blocked", "Blocked"], ["done", "Done"]];
export const VERBS = [["hands-to", "hands to"], ["calls", "calls"], ["blocks", "blocks"], ["waits-for", "waits for"]];
export const LINES = [["solid", "Solid"], ["dashed", "Dashed"], ["dotted", "Dotted"]];
export const ENDS = [["end", "One arrow"], ["both", "Both ways"], ["none", "No arrows"]];
export const ROUTES = [["curved", "Curved"], ["straight", "Straight"], ["elbow", "Right angles"]];
export const FAMILIES = [["construct", "Cadence"], ["work", "Work"], ["needs", "Your call"], ["estate", "Estate"], ["flow", "Flow"]];

const kinds = (family, words) => words.split(",").map((w) => { const [id, label] = w.split(":"); return { id, label, family, icon: `mods/astrolabe-studio/icons/part-${id}.svg` }; });
// The parts that ship. An installed plugin adds its own (plugin.js).
export const PARTS = [
  ...kinds("construct", "skill:Skill,agent:Agent,hook:Hook,guard:Guard,rule:Rule,command:Command,plugin:Plugin,mcp:MCP tool,mod:Mod,session:Session,worktree:Worktree,reviewer:Reviewer"),
  ...kinds("work", "issue:Issue,plan:Plan doc,pr:Pull request,routine:Routine,ci:CI run,release:Release"),
  ...kinds("needs", "gate:Sign-off gate,desk:Desk item"),
  ...kinds("flow", "start:Start,end:End,step:Step,decision:Decision,loop:Loop,parallel:Parallel,wait:Wait,retry:Retry,error:Error handler,state:State,statemachine:State machine,event:Event,queue:Queue,store:Data store,service:Service,actor:Actor,note:Note"),
];
const UNKNOWN = { id: "unknown", label: "Part", family: "construct", icon: "mods/astrolabe-studio/icons/part-unknown.svg" };
// A kind's part. `extra`: the plugin's. A kind nobody knows still draws, under its own id.
export const partOf = (kind, extra = []) => PARTS.find((p) => p.id === kind) ?? extra.find((p) => p.id === kind) ?? { ...UNKNOWN, label: tidy(kind, 40) || UNKNOWN.label };

export const LIMITS = { nodes: 300, links: 600, coordinate: 10000, span: 12, label: 120, title: 120, statuses: 12, words: 80, bend: 8 };
export const FINE = 4; // a part sits on a quarter of a cell
const ID = /^[A-Za-z0-9_-]{1,64}$/;
export const isId = (v) => typeof v === "string" && ID.test(v);

// ---- text ----

// Text from a file as one safe line: no control or invisible characters or half an emoji (the app can't draw one), `max` characters at most.
export function tidy(v, max = 200) {
  if (typeof v !== "string") return "";
  // A label can be a whole document: only as much as could show is looked at.
  const line = Array.from(v.slice(0, max * 8).replace(/[\p{Cc}\p{Cf}\p{Cs}\u2028\u2029\u115F\u1160\u3164\uFFA0\u2800]/gu, " ").replace(/\s+/g, " ").trim());
  return line.length > max ? `${line.slice(0, max - 1).join("")}…` : line.join("");
}

// A label on at most two lines of about `width` letters each.
export function twoLines(label, width = 17) {
  const lines = [""];
  for (const word of tidy(label, LIMITS.label).split(" ")) {
    const last = lines.length - 1, next = `${lines[last]} ${word}`.trim();
    if (Array.from(next).length > width && lines[last] && lines.length < 2) lines.push(word);
    else lines[last] = next;
  }
  return lines.map((l) => { const s = Array.from(l); return s.length > width + 2 ? `${s.slice(0, width + 1).join("")}…` : l; });
}

const byCodePoint = (a, b) => { const x = Array.from(a), y = Array.from(b); for (let i = 0; i < x.length && i < y.length; i++) if (x[i] !== y[i]) return x[i].codePointAt(0) - y[i].codePointAt(0); return x.length - y.length; };

// JSON as the page writes it: keys sorted, two spaces, everything past "~" escaped, no newline at the end.
export function canonical(value, indent = "") {
  const inner = `${indent}  `;
  if (typeof value === "string") return JSON.stringify(value).replace(/[\u007f-\uffff]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
  if (Array.isArray(value)) return value.length ? `[\n${value.map((v) => inner + canonical(v, inner)).join(",\n")}\n${indent}]` : "[]";
  if (value && typeof value === "object") {
    const keys = Object.keys(value).filter((k) => value[k] !== undefined).sort(byCodePoint);
    return keys.length ? `{\n${keys.map((k) => `${inner}${canonical(k)}: ${canonical(value[k], inner)}`).join(",\n")}\n${indent}}` : "{}";
  }
  return JSON.stringify(value ?? null);
}

// ---- reading and writing ----

const LISTS = ["nodes", "links", "questions", "statuses"];
const isObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);

// A board file's text. → { board } or { error }: one line on why it can't open.
export function readBoard(text) {
  let raw;
  try { raw = JSON.parse(text); } catch { return { error: "it isn't valid JSON" }; }
  if (!isObject(raw) || !isObject(raw.board)) return { error: "it isn't a Studio board" };
  if (raw.schema !== 1) return { error: `it is written for another version of Studio (${tidy(typeof raw.schema === "object" ? "" : String(raw.schema), 12) || "none"})` };
  if (!isId(raw.board.id)) return { error: "its board has no usable id" };
  const board = { ...raw };
  for (const list of LISTS) {
    if (raw[list] === undefined) board[list] = [];
    else if (!Array.isArray(raw[list])) return { error: `its ${list} aren't a list` };
    const seen = new Set();
    for (const item of board[list]) {
      if (!isObject(item) || !isId(item.id)) return { error: `one of its ${list} has no usable id` };
      if (seen.has(item.id)) return { error: `two of its ${list} share the id ${item.id}` };
      seen.add(item.id);
    }
  }
  if (board.nodes.length > LIMITS.nodes || board.links.length > LIMITS.links) return { error: `it holds more than ${LIMITS.nodes} parts or ${LIMITS.links} wires` };
  return { board };
}

// The file's text for a board, with what each box holds worked out afresh.
export function boardText(board) {
  const { parent, contains } = nesting(board.nodes);
  const sorted = (list) => [...list].sort((a, b) => byCodePoint(a.id, b.id));
  return canonical({ ...board,
    nodes: sorted(board.nodes).map(({ inside: _i, contains: _c, ...n }) => ({ ...n, ...(parent.has(n.id) ? { inside: parent.get(n.id) } : {}), ...(contains.has(n.id) ? { contains: contains.get(n.id) } : {}) })),
    links: sorted(board.links), questions: sorted(board.questions), statuses: sorted(board.statuses) });
}

export const newBoard = (id, title) => ({ schema: 1, board: { archived: false, id, title }, nodes: [], links: [], questions: [], statuses: [] });

// A fresh id: `prefix-` and what `taken` doesn't hold yet. `random` gives 0 to 1.
export function freshId(prefix, taken, random = Math.random) {
  for (;;) {
    const id = `${prefix}-${Array.from({ length: 6 }, () => "abcdefghijkmnpqrstuvwxyz23456789"[Math.floor(random() * 32)]).join("")}`;
    if (!taken.has(id)) return id;
  }
}

// A board's id from its title: "Build loop" → "build-loop", then "build-loop-2".
export function boardId(title, taken) {
  const base = tidy(title, 48).normalize("NFKD").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "board";
  for (let i = 1; ; i++) { const id = i === 1 ? base : `${base}-${i}`; if (!taken.has(id)) return id; }
}

// ---- the grid ----

const isCell = (v) => Number.isInteger(v) && Math.abs(v) <= LIMITS.coordinate;
const span = (v) => (Number.isInteger(v) && v >= 1 && v <= LIMITS.span ? v : 1);
// The cells a node covers, or null when the file gave it no place.
export const cells = (n) => (isCell(n.x) && isCell(n.y) ? { x: n.x, y: n.y, w: span(n.w), h: span(n.h) } : null);
export const isBox = (n) => span(n.w) * span(n.h) > 1;
const fine = (v) => (Number.isInteger(v) && Math.abs(v) <= FINE / 2 ? v : 0);
// How far a part sits from its cell's middle, in quarter cells. A box is always on whole cells.
export const nudge = (n) => (isBox(n) ? { x: 0, y: 0 } : { x: fine(n.dx), y: fine(n.dy) });
const known = (list, v, usual) => (list.some((l) => l[0] === v) ? v : usual);
// How a wire is drawn, whatever its file says. line: null when what it does decides.
export const wireLook = (link) => ({ line: known(LINES, link.line, null), ends: known(ENDS, link.ends, "end"), route: known(ROUTES, link.route, "curved"),
  bend: Number.isInteger(link.bend) && Math.abs(link.bend) <= LIMITS.bend ? link.bend : 0 });
const covers = (c, n) => n.x >= c.x && n.y >= c.y && n.x + n.w <= c.x + c.w && n.y + n.h <= c.y + c.h;

// Which box each node sits in (the smallest that covers it), and what each box holds in reading order.
function nesting(nodes) {
  const all = nodes.map((n) => ({ id: n.id, ...cells(n) })).filter((r) => r.w);
  const boxes = all.filter((r) => r.w * r.h > 1).sort((a, b) => a.w * a.h - b.w * b.h || byCodePoint(a.id, b.id));
  const parent = new Map(), contains = new Map();
  for (const n of [...all].sort((a, b) => a.y - b.y || a.x - b.x || byCodePoint(a.id, b.id))) {
    const box = boxes.find((b) => b.id !== n.id && b.w * b.h > n.w * n.h && covers(b, n));
    if (!box) continue;
    parent.set(n.id, box.id);
    contains.set(box.id, [...(contains.get(box.id) ?? []), n.id]);
  }
  return { parent, contains };
}

// Every node inside a box, boxes in it included.
export function within(board, id) {
  const box = board.nodes.find((n) => n.id === id), c = box && cells(box);
  if (!c || !isBox(box)) return [];
  return board.nodes.filter((n) => { const r = cells(n); return r && n.id !== id && r.w * r.h < c.w * c.h && covers(c, r); }).map((n) => n.id);
}

export const partAt = (board, x, y) => board.nodes.find((n) => !isBox(n) && n.x === x && n.y === y) ?? null;

// The empty cell closest to (x, y), the same row first, to the right first.
export function freeCell(board, x, y) {
  const taken = new Set(board.nodes.filter((n) => !isBox(n)).map((n) => `${n.x},${n.y}`));
  for (let r = 0; ; r++) for (let dy = 0; dy <= r; dy++) for (const [cx, cy] of [[x + r - dy, y + dy], [x + r - dy, y - dy], [x - r + dy, y + dy], [x - r + dy, y - dy]]) if (!taken.has(`${cx},${cy}`)) return { x: cx, y: cy };
}

// ---- edits: each returns a new board, or the same one when nothing changes ----

const differs = (item, change) => Object.keys(change).some((k) => item[k] !== change[k]);
const patch = (board, list, id, change) => (board[list].some((item) => item.id === id && differs(item, change)) ? { ...board, [list]: board[list].map((item) => (item.id === id ? { ...item, ...change } : item)) } : board);

export const setBoard = (board, change) => (differs(board.board, change) ? { ...board, board: { ...board.board, ...change } } : board);
export const setNode = (board, id, change) => patch(board, "nodes", id, change);
export const setLink = (board, id, change) => patch(board, "links", id, change);

// A new part at a cell, wired from `from` when given. → { board, id } or null when the board is full.
export function addPart(board, part, at, from = null, random = Math.random) {
  if (board.nodes.length >= LIMITS.nodes) return null;
  const id = freshId(part.id, new Set(board.nodes.map((n) => n.id)), random);
  const spot = partAt(board, at.x, at.y) ? freeCell(board, at.x, at.y) : at;
  const next = { ...board, nodes: [...board.nodes, { id, kind: part.id, label: part.label, state: "idle", x: spot.x, y: spot.y }] };
  return { board: from ? addLink(next, from, id, random)?.board ?? next : next, id };
}

// A wire, "hands to". → { board, id } or null: to itself, there already, an end that is gone, or no room.
export function addLink(board, from, to, random = Math.random) {
  if (from === to || ![from, to].every((end) => board.nodes.some((n) => n.id === end)) || board.links.length >= LIMITS.links || board.links.some((l) => l.from === from && l.to === to)) return null;
  const id = freshId("wire", new Set(board.links.map((l) => l.id)), random);
  return { board: { ...board, links: [...board.links, { id, from, to, verb: "hands-to" }] }, id };
}

// Removes a part with its wires, or a wire. A box goes alone; what it held stays.
export const remove = (board, id) => (board.nodes.some((n) => n.id === id)
  ? { ...board, nodes: board.nodes.filter((n) => n.id !== id), links: board.links.filter((l) => l.from !== id && l.to !== id) }
  : { ...board, links: board.links.filter((l) => l.id !== id) });

// Moves nodes, each by its own [x, y] in quarter cells, a box with everything in it and on whole cells.
// The same board when a part would land on another, or off the grid.
export function shift(board, by) {
  const all = new Map();
  const boxesFirst = [...by].map(([id, d]) => [board.nodes.find((n) => n.id === id), d]).filter(([n]) => n && cells(n)).sort(([a], [b]) => { const x = cells(a), y = cells(b); return y.w * y.h - x.w * x.h; });
  for (const [n, [x, y]] of boxesFirst) {
    if (all.has(n.id)) continue; // it goes with the box it is in
    const step = isBox(n) ? [Math.round(x / FINE) * FINE, Math.round(y / FINE) * FINE] : [x, y];
    for (const id of [n.id, ...within(board, n.id)]) all.set(id, step);
  }
  const still = new Set(board.nodes.filter((n) => !all.has(n.id) && !isBox(n)).map((n) => `${n.x},${n.y}`)), moved = new Map();
  for (const n of board.nodes) {
    const step = cells(n) && all.get(n.id);
    if (!step) continue;
    const off = nudge(n), qx = n.x * FINE + off.x + step[0], qy = n.y * FINE + off.y + step[1], x = Math.round(qx / FINE) + 0, y = Math.round(qy / FINE) + 0;
    if (!isCell(x) || !isCell(y)) return board;
    if (!isBox(n)) { if (still.has(`${x},${y}`)) return board; still.add(`${x},${y}`); }
    // A shift is written only where there is one, or where there was.
    const own = (key, v) => (!isBox(n) && (v || n[key] !== undefined) ? { [key]: v } : {}), next = { ...n, x, y, ...own("dx", qx - x * FINE), ...own("dy", qy - y * FINE) };
    if (differs(n, next)) moved.set(n.id, next);
  }
  return moved.size ? { ...board, nodes: board.nodes.map((n) => moved.get(n.id) ?? n) } : board;
}

// Moves nodes together by quarter cells. One box among them puts them all on whole cells, so they keep their places beside it.
export function moveAll(board, ids, qx, qy) {
  const whole = ids.some((id) => { const n = board.nodes.find((v) => v.id === id); return n && isBox(n); }), step = whole ? [Math.round(qx / FINE) * FINE, Math.round(qy / FINE) * FINE] : [qx, qy];
  return step[0] || step[1] ? shift(board, new Map(ids.map((id) => [id, step]))) : board;
}

// Moves a node by whole cells.
export const move = (board, id, dx, dy) => moveAll(board, [id], dx * FINE, dy * FINE);

// Lines nodes up: "row" and "column" put them in one line, none on another; "across" and "down" make the
// gaps between them equal. The first stays where it is, and for the last two the last one too.
export function arrange(board, ids, how) {
  const items = ids.filter((id) => !ids.some((o) => o !== id && within(board, o).includes(id))).flatMap((id) => {
    const n = board.nodes.find((v) => v.id === id), c = n && cells(n), off = c && nudge(n);
    return c ? [{ id, at: [c.x * FINE + off.x, c.y * FINE + off.y], size: [c.w * FINE, c.h * FINE] }] : [];
  });
  const m = how === "row" || how === "across" ? 0 : 1, side = 1 - m, line = how === "row" || how === "column";
  if (items.length < (line ? 2 : 3)) return board;
  items.sort((a, b) => a.at[m] - b.at[m] || a.at[side] - b.at[side] || byCodePoint(a.id, b.id));
  const by = new Map(), put = (it, along, across) => { const d = [0, 0]; d[m] = along - it.at[m]; d[side] = across - it.at[side]; by.set(it.id, d); };
  let next = items[0].at[m];
  if (line) for (const it of items) { const along = Math.max(it.at[m], next); put(it, along, items[0].at[side]); next = along + it.size[m]; }
  else {
    const last = items[items.length - 1], gap = Math.max(0, (last.at[m] - next - items.slice(0, -1).reduce((n, it) => n + it.size[m], 0)) / (items.length - 1));
    items.forEach((it, i) => { if (i < items.length - 1 || gap === 0) put(it, Math.round(next), it.at[side]); next += it.size[m] + gap; });
  }
  return shift(board, by);
}

// A node of another kind, its wires and place kept. A name nobody typed is its kind's, so it goes along.
export function setKind(board, id, part, extra = []) {
  const n = board.nodes.find((v) => v.id === id);
  return n ? setNode(board, id, { kind: part.id, ...(n.label === partOf(n.kind, extra).label ? { label: part.label } : {}) }) : board;
}

// ---- parts on the clipboard: the text Cadence Studio's page copies and pastes too ----

const CLIP = "cadence-studio-parts", CLIP_MOST = 8e6, KIND = /^[a-z][a-z0-9-]{0,40}$/;
const text = (v, max) => typeof v === "string" && Array.from(v.slice(0, max * 2 + 2)).length <= max && v.length <= max * 2;

// The nodes with what their boxes hold and the wires between them: { text, ids }, or { error } when pasting
// wouldn't bring all of it back; null for none.
export function copyParts(board, ids) {
  const take = new Set(ids.flatMap((id) => [id, ...within(board, id)])), nodes = board.nodes.filter((n) => take.has(n.id) && cells(n));
  if (!nodes.length) return null;
  const on = new Set(nodes.map((n) => n.id));
  const links = board.links.filter((l) => on.has(l.from) && on.has(l.to));
  const raw = JSON.stringify({ format: CLIP, nodes: nodes.map(({ id, inside: _i, contains: _c, ...data }) => ({ id, data })), links: links.map(({ id: _id, ...data }) => ({ data })) });
  const back = readParts(raw), says = (v) => typeof v === "string" && v !== "";
  const kept = back && nodes.filter((n) => { const b = back.nodes.find((v) => v.id === n.id)?.node; return b && ["note", "ref"].every((k) => !says(n[k]) || b[k] === n[k]); }).length + back.links.length;
  const lost = nodes.length + links.length - (kept ?? 0);
  return lost ? { error: `${lost} of these can't be copied whole, so nothing was copied.` } : { text: raw, ids: nodes.map((n) => n.id) };
}

// What copied text holds, which anyone may have written: only fields a board knows, each checked.
function readParts(raw) {
  if (typeof raw !== "string" || raw.length > CLIP_MOST || !raw.includes(CLIP)) return null;
  let clip;
  try { clip = JSON.parse(raw); } catch { return null; }
  if (!isObject(clip) || clip.format !== CLIP || !Array.isArray(clip.nodes) || clip.nodes.length > LIMITS.nodes) return null;
  const seen = new Set(), nodes = clip.nodes.flatMap((n) => {
    const d = isObject(n) && isObject(n.data) ? n.data : null;
    if (!d || typeof n.id !== "string" || seen.has(n.id) || !KIND.test(d.kind) || !text(d.label, LIMITS.label) || !isCell(d.x) || !isCell(d.y)) return [];
    seen.add(n.id);
    const size = (v) => Number.isInteger(v) && v >= 1 && v <= LIMITS.span, node = { kind: d.kind, label: d.label, state: typeof d.state === "string" ? d.state : "idle", x: d.x, y: d.y };
    for (const k of ["w", "h"]) if (size(d[k])) node[k] = d[k];
    for (const k of ["dx", "dy"]) if (fine(d[k])) node[k] = d[k];
    if (text(d.note, 2000) && d.note) node.note = d.note;
    if (text(d.ref, 500) && d.ref) node.ref = d.ref;
    return [{ id: n.id, node }];
  });
  const links = (Array.isArray(clip.links) ? clip.links.slice(0, LIMITS.links) : []).flatMap((l) => {
    const d = isObject(l) && isObject(l.data) ? l.data : null;
    if (!d || !seen.has(d.from) || !seen.has(d.to) || d.from === d.to) return [];
    const link = { from: d.from, to: d.to }, { bend } = wireLook(d);
    for (const [k, list] of [["verb", VERBS], ["line", LINES], ["ends", ENDS], ["route", ROUTES]]) if (list.some((v) => v[0] === d[k])) link[k] = d[k];
    if (bend) link.bend = bend;
    if (text(d.label, LIMITS.words) && d.label) link.label = d.label;
    return [link];
  });
  return nodes.length ? { nodes, links } : null;
}

// Copied parts put on the board as new ones: the top left one at cell `at`, else just below where they were,
// or the nearest place where nothing is in the way. → { board, ids } or { error }.
export function pasteParts(board, raw, at = null, random = Math.random) {
  const clip = readParts(raw);
  if (!clip) return { error: "There are no Studio parts to paste. Copy some first." };
  if (board.nodes.length + clip.nodes.length > LIMITS.nodes || board.links.length + clip.links.length > LIMITS.links) return { error: `A board holds ${LIMITS.nodes} parts and ${LIMITS.links} wires at most.` };
  const rects = clip.nodes.map((n) => cells(n.node)), here = board.nodes.flatMap((n) => cells(n) ?? []);
  const left = Math.min(...rects.map((r) => r.x)), top = Math.min(...rects.map((r) => r.y)), aim = at ?? { x: left, y: Math.max(...rects.map((r) => r.y + r.h)) };
  const meet = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
  // In a box with room is a clear place too.
  const clear = (dx, dy) => rects.every((r) => { const p = { ...r, x: r.x + dx, y: r.y + dy }; return isCell(p.x) && isCell(p.y) && here.every((o) => !meet(p, o) || (o.w * o.h > r.w * r.h && covers(o, p))); });
  let spot = null;
  for (let ring = 0; ring <= 40 && !spot; ring++) {
    const tries = [];
    for (let i = -ring; i <= ring; i++) for (let j = -ring; j <= ring; j++) if (Math.max(Math.abs(i), Math.abs(j)) === ring) tries.push([i, j]);
    tries.sort((a, b) => a[0] * a[0] + a[1] * a[1] - b[0] * b[0] - b[1] * b[1] || b[1] - a[1] || b[0] - a[0]);
    const found = tries.find(([i, j]) => clear(aim.x - left + i, aim.y - top + j));
    if (found) spot = { x: aim.x - left + found[0], y: aim.y - top + found[1] };
  }
  if (!spot) return { error: "There is no room for them near there." };
  const states = new Set([...STATES.map((s) => s[0]), ...board.statuses.map((s) => s.id)]), taken = new Set(board.nodes.map((n) => n.id)), wired = new Set(board.links.map((l) => l.id)), ids = new Map();
  const nodes = clip.nodes.map(({ id, node }) => {
    const fresh = freshId(node.kind, taken, random);
    taken.add(fresh); ids.set(id, fresh);
    return { id: fresh, ...node, state: states.has(node.state) ? node.state : "idle", x: node.x + spot.x, y: node.y + spot.y };
  });
  const links = clip.links.map((l) => { const id = freshId("wire", wired, random); wired.add(id); return { id, ...l, from: ids.get(l.from), to: ids.get(l.to) }; });
  return { board: { ...board, nodes: [...board.nodes, ...nodes], links: [...board.links, ...links] }, ids: nodes.map((n) => n.id) };
}

// A node over w by h cells: 1 to 12 each way. A box shrunk onto a part it held moves beside it.
export function resize(board, id, w, h) {
  const n = board.nodes.find((node) => node.id === id);
  const fit = (v) => Math.max(1, Math.min(LIMITS.span, Math.round(v)));
  if (!n || (span(n.w) === fit(w) && span(n.h) === fit(h))) return board;
  const alone = fit(w) * fit(h) === 1 && board.nodes.some((node) => node.id !== id && !isBox(node) && node.x === n.x && node.y === n.y);
  return setNode(board, id, { w: fit(w), h: fit(h), ...(alone ? freeCell(board, n.x, n.y) : {}) });
}

// How many parts have no place on the grid, so aren't drawn.
export const unplaced = (board) => board.nodes.filter((n) => !cells(n)).length;
export const stateLabel = (board, id) => STATES.find((s) => s[0] === id)?.[1] ?? (tidy(board.statuses.find((s) => s.id === id)?.label, 40) || "Idle");
