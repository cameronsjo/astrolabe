// FORK(astrolabe-studio): the Studio board as this pane uses it: reading and writing a board file, the parts
// that ship, and the edits. The rules both Studios share are in core-board.js. No herdr import, so
// scripts/fork/astrolabe-studio.test.ts runs it on plain values.
//
// A board file is Cadence Studio's own export (schema 1), so a board copied out of its page opens
// here and one drawn here pastes back:
//   { schema, board: { id, title, ask?, archived }, nodes, links, questions, statuses }
//   node: { id, kind, label, state, x, y, w?, h?, dx?, dy?, now?, note?, ref? } on a grid of cells; one over
//   more than one cell is a box around the parts in its cells. dx, dy: a part's shift in quarter cells,
//   -2 to 2. link: { id, from, to, verb?, label?, line?, ends?, route?, bend? }: how a wire is drawn
//   when that isn't the usual way, and its bend in quarter cells.
// Fields this pane doesn't draw are kept as they were read. A board is never changed in place: each
// edit returns a new one, so undo is the old one.

import * as core from "./core-board.js";
import { LIMITS, STATES, byCodePoint, canonical, cells, freeCell, isId, isObject, partAt } from "./core-board.js";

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

// ---- reading and writing ----

const LISTS = ["nodes", "links", "questions", "statuses"];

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
  const { parent, contains } = core.nesting(board.nodes);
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

// Why an edit was refused, when that can't be seen on the board. `box`: a box was moved or resized.
export const refusal = (made, box = false) => (made.error === "partial-overlap" ? "A box can't cut across another box, so nothing changed."
  : made.error === "occupied-cell" && box ? "Something else has exactly that place already, so nothing changed." : null);

// A node of another kind, its wires and place kept. A name nobody typed is its kind's, so it goes along.
export function setKind(board, id, part, extra = []) {
  const n = board.nodes.find((v) => v.id === id);
  return n ? setNode(board, id, { kind: part.id, ...(n.label === partOf(n.kind, extra).label ? { label: part.label } : {}) }) : board;
}

// ---- parts on the clipboard: the text Cadence Studio's page copies and pastes too ----

// The nodes with what their boxes hold and the wires between them: { text, ids }, or { error } when pasting
// wouldn't bring all of it back; null for none.
export function copyParts(board, ids) {
  const made = core.copyParts(board, ids);
  if (made.error === "not-found") return null;
  return made.error ? { error: `${made.count ? `${made.count} of these can't be copied whole` : "This is too much to copy at once"}, so nothing was copied.` } : made;
}

// Copied parts put on the board as new ones: the top left one at cell `at`, else just below where they were,
// or the nearest place where nothing is in the way. → { board, ids } or { error }.
export function pasteParts(board, raw, at = null, random = Math.random) {
  const made = core.pasteParts(board, raw, (_list, kind, taken) => freshId(kind ?? "wire", taken, random), { at });
  if (!made.error) return made;
  if (made.error === "nothing-to-paste") return { error: "There are no Studio parts to paste. Copy some first." };
  if (made.error === "over-limit") return { error: `A board holds ${LIMITS.nodes} parts and ${LIMITS.links} wires at most.` };
  return { error: "There is no room for them near there." };
}

// A node over w by h cells, 1 to 12 each way: { board } or { error }. A box shrunk onto a part it held moves beside it.
export function sized(board, id, w, h) {
  const n = board.nodes.find((node) => node.id === id), fit = (v) => Math.max(1, Math.min(LIMITS.span, Math.round(v)));
  const made = core.resize(board, id, fit(w), fit(h));
  if (made.error !== "occupied-cell" || fit(w) * fit(h) > 1) return made;
  return { board: setNode(board, id, { w: 1, h: 1, ...freeCell(board, n.x, n.y) }) };
}
export const resize = (board, id, w, h) => sized(board, id, w, h).board ?? board;

// A part made into a box: 3 by 2 cells, or as much of that as the box it is in has room for.
export function boxed(board, id) {
  const tries = [[3, 2], [2, 2], [3, 1], [2, 1], [1, 2]].map(([w, h]) => sized(board, id, w, h));
  return tries.find((made) => made.board) ?? tries[0];
}

// How many parts have no place on the grid, so aren't drawn.
export const unplaced = (board) => board.nodes.filter((n) => !cells(n)).length;
export const stateLabel = (board, id) => STATES.find((s) => s[0] === id)?.[1] ?? (tidy(board.statuses.find((s) => s.id === id)?.label, 40) || "Idle");
