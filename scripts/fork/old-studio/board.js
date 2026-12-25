// FORK(astrolabe-studio): the Studio board, its pure rules: reading and writing a board file, what sits
// where, and the edits. No herdr import, so scripts/fork/astrolabe-studio.test.ts runs it on plain
// values.
//
// A board file is Cadence Studio's own export (schema 1), so a board copied out of its page opens
// here and one drawn here pastes back:
//   { schema, board: { id, title, ask?, archived }, nodes, links, questions, statuses }
//   node: { id, kind, label, state, x, y, w?, h?, note?, ref? } on a grid of cells; one over more
//   than one cell is a box around the parts in its cells. link: { id, from, to, verb?, label? }.
// Fields this pane doesn't draw are kept as they were read. A board is never changed in place: each
// edit returns a new one, so undo is the old one.

export const STATES = [["idle", "Idle"], ["running", "Running"], ["waiting", "Waiting on you"], ["blocked", "Blocked"], ["done", "Done"]];
export const VERBS = [["hands-to", "hands to"], ["calls", "calls"], ["blocks", "blocks"], ["waits-for", "waits for"]];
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

export const LIMITS = { nodes: 300, links: 600, coordinate: 10000, span: 12, label: 120, title: 120, statuses: 12 };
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

// Moves a node by whole cells, a box with everything in it. The same board when a part would land
// on another, or off the grid.
export function move(board, id, dx, dy) {
  if (!dx && !dy) return board;
  const moving = new Set([id, ...within(board, id)]);
  const still = new Set(board.nodes.filter((n) => !moving.has(n.id) && !isBox(n)).map((n) => `${n.x},${n.y}`));
  const shifted = board.nodes.filter((n) => moving.has(n.id) && cells(n)).map((n) => ({ ...n, x: n.x + dx, y: n.y + dy }));
  if (!shifted.length || shifted.some((n) => !isCell(n.x) || !isCell(n.y) || (!isBox(n) && still.has(`${n.x},${n.y}`)))) return board;
  const at = new Map(shifted.map((n) => [n.id, n]));
  return { ...board, nodes: board.nodes.map((n) => at.get(n.id) ?? n) };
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
