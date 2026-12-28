// FORK(astrolabe-studio): Studio's shared core against the cases both Studios must pass. Cadence Studio's page
// runs the same cases through its own store, so a change to an answer here is a change to both.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";

const file = new URL("../../defaults/mods/astrolabe-studio/core-board.js", import.meta.url);
const C = await import(file.href);
const W = await import(new URL("../../defaults/mods/astrolabe-studio/core-wires.js", import.meta.url).href);
const T = await import(new URL("../../defaults/mods/astrolabe-studio/core-tidy.js", import.meta.url).href);
const { cases, wires, size, tidy } = JSON.parse(await readFile(new URL("studio-core-cases.json", import.meta.url), "utf8"));

const boardOf = (b: any) => ({
  nodes: b.nodes.map((n: any) => ({ kind: "step", label: n.id, state: "idle", ...n })),
  links: (b.links ?? []).map(([from, to]: string[]) => ({ id: `${from}-${to}`, from, to })), questions: [], statuses: [],
});
const line = (n: any) => [n.x, n.y, n.w ?? 1, n.h ?? 1, n.dx ?? 0, n.dy ?? 0];
// What an edit did: the places that changed, or why it was refused.
function did(was: any, made: any) {
  if (made.error) return { error: made.error };
  const before = new Map(was.nodes.map((n: any) => [n.id, String(line(n))]));
  return { places: Object.fromEntries(made.board.nodes.filter((n: any) => before.get(n.id) !== String(line(n))).map((n: any) => [before.has(n.id) ? n.id : `${n.label} copy`, line(n)])) };
}
const run: Record<string, (b: any, a: any[]) => any> = {
  free: (b, [x, y]) => C.freeCell(b, x, y),
  move: (b, [ids, x, y, near = false]) => did(b, C.moveAll(b, ids, x, y, { near })),
  arrange: (b, [ids, how]) => did(b, C.arrange(b, ids, how)),
  resize: (b, [id, w, h]) => did(b, C.resize(b, id, w, h)),
  paste: (b, [ids, at]) => { let n = 0; const made = C.pasteParts(b, C.copyParts(b, ids).text, () => `new${n++}`, { at }); return { ...did(b, made), links: made.board.links.length }; },
  holds: (b) => Object.fromEntries(C.nesting(b.nodes).contains),
};

for (const c of cases) test(`core: ${c.name}`, () => {
  const board = boardOf(c.board), was = JSON.stringify(board);
  expect(run[c.op](board, c.args)).toEqual(c.gives);
  expect(JSON.stringify(board)).toBe(was); // never changed in place
});

for (const c of tidy) test(`core: tidy, ${c.name}`, () => {
  const { way, w, h, spots } = T.planTidy(c.nodes, c.links, c.view, c.size);
  expect({ way, w, h, spots: Object.fromEntries(spots) }).toEqual(c.gives);
});

const tenth = (v: any): any => (typeof v === "number" ? Math.round(v * 10) / 10 + 0 : Array.isArray(v) ? v.map(tenth) : v);
for (const c of wires) test(`core: wires ${c.name}`, () => {
  const ways = W.routeWires(c.links, new Map(Object.entries(c.places)), size);
  expect(Object.fromEntries([...ways].map(([id, w]: any) => [id, { steps: tenth(w.steps), mid: tenth(w.mid), axis: w.axis, words: tenth([w.words.x, w.words.y, w.words.anchor]) }]))).toEqual(c.gives);
});

for (const name of ["core-board.js", "core-wires.js", "core-tidy.js"]) test(`core: ${name} stands alone, in the form the page's build can turn into a plain script`, async () => {
  const source = await readFile(new URL(name, file), "utf8");
  expect(source).not.toMatch(/^\s*import\b/m);
  expect(source.match(/^export /gm)!.length).toBe(source.match(/^export (const|function) \w+/gm)!.length);
  expect(source.toLowerCase()).not.toContain("</script");
});

test("core: text sorts and escapes as Python writes it", () => {
  expect(["\u{1F600}", "\uE000", "b", "a", "ab"].sort(C.byCodePoint)).toEqual(["a", "ab", "b", "\uE000", "\u{1F600}"]);
  expect(C.canonical({ b: "é\u007f", a: [], c: undefined, d: { z: null } })).toBe('{\n  "a": [],\n  "b": "\\u00e9\\u007f",\n  "d": {\n    "z": null\n  }\n}');
});

test("core: copying never loses a part, and pasting takes only what a board knows", () => {
  const b = boardOf({ nodes: [{ id: "a", x: 0, y: 0 }, { id: "b", x: 1, y: 0 }], links: [["a", "b"]] });
  const change = (more: any) => ({ ...b, nodes: b.nodes.map((n: any) => (n.id === "a" ? { ...n, ...more } : n)) });
  expect(C.copyParts(change({ note: "x".repeat(2001) }), ["a", "b"])).toEqual({ error: "cannot-copy", count: 1 });
  expect(C.copyParts(change({ kind: "No Such" }), ["a", "b"])).toEqual({ error: "cannot-copy", count: 2 }); // its wire goes too
  expect(C.copyParts(b, ["a"], { kinds: new Set(["plan"]) })).toEqual({ error: "cannot-copy", count: 1 });
  expect(C.copyParts(b, ["gone"])).toEqual({ error: "not-found" });
  const full = { now: "121 new", note: "n", ref: "r", dx: 1, dy: -1 };
  expect(C.pasteParts(b, C.copyParts(change(full), ["a"]).text, () => "n").board.nodes[2]).toMatchObject(full);
  const crowd = boardOf({ nodes: Array.from({ length: 301 }, (_v, i) => ({ id: `n${i}`, x: i, y: 0 })) });
  expect(C.copyParts(crowd, crowd.nodes.map((n: any) => n.id))).toEqual({ error: "cannot-copy" });
  const text = JSON.stringify({ format: "cadence-studio-parts", nodes: [{ id: "a", data: { kind: "step", label: "A", x: 0, y: 0, dx: 9, evil: 1, __proto__: { w: 5 } } }, { id: "z", data: { kind: "step", label: "", x: 0, y: 0 } }], links: [{ data: { from: "a", to: "z" } }] });
  expect(C.readParts(text)).toEqual({ nodes: [{ id: "a", data: { kind: "step", label: "A", state: "idle", x: 0, y: 0 } }], links: [] });
  expect(C.pasteParts(b, text, () => null)).toEqual({ error: "id-clash" });
  expect(C.pasteParts(b, text, () => "n", { at: { x: 0, y: 0 }, shift: { dx: 0, dy: 2 } })).toMatchObject({ error: "occupied-cell" });
  expect(C.pasteParts(b, "hello", () => "n")).toEqual({ error: "nothing-to-paste" });
});

test("core: a plan of places keeps every part in its box, or moves as a whole", () => {
  const b = boardOf({ nodes: [{ id: "box", x: 0, y: 0, w: 2, h: 2 }, { id: "a", x: 0, y: 0 }, { id: "c", x: 3, y: 0 }] });
  expect(C.placeAll(b, new Map([["a", { x: 12, y: 4 }]]))).toEqual({ error: "no-room" });
  expect(C.placeAll(b, new Map([["a", { x: 4, y: 4 }]])).board.nodes[1]).toMatchObject({ x: 1, y: 1 });
  expect(C.placeAll(b, new Map([["c", { x: 0, y: 0 }]]), { near: true }).board.nodes[2]).toMatchObject({ x: -1, y: 0 }); // the other cells near it are in the box
  expect(C.placeAll(b, new Map([["box", { x: 0, y: 0, w: 13, h: 2 }]]))).toEqual({ error: "bad-size" });
});

test("core: a check of any change: what a new part may not land on, and what was so before", () => {
  const n = (id: string, x: number, y: number, more = {}) => ({ id, x, y, ...more }), on = (...ids: string[]) => new Set(ids);
  const a = n("a", 0, 0), box = n("box", 2, 0, { w: 3, h: 2 });
  expect(C.check([a], [a, n("new", 0, 0)], on("new"))).toEqual({ error: "occupied-cell", x: 0, y: 0 });
  expect(C.check([a], [a, n("new", 0, 0, { dy: 2 })], on("new"))).toMatchObject({ error: "occupied-cell" });
  expect(C.check([n("a", 0, 0, { dy: -2 })], [n("a", 0, 0, { dy: -2 }), n("new", 0, 0, { dy: 1 })], on("new"))).toBeNull();
  expect(C.check([box], [box, n("new", 4, 1, { w: 2, h: 2 })], on("new"))).toEqual({ error: "partial-overlap" });
  expect(C.check([a, n("lost", null as any, 0)], [a, n("lost", 0, 0)], on("lost"))).toMatchObject({ error: "occupied-cell" }); // it had no place before
  expect(C.check([a], [a, box, n("two", 4, 1, { w: 2, h: 2 })], on("box", "two"))).toBeNull(); // they came like that
});
