// FORK(astrolabe-studio): the Studio pane (CAM-2996): the board file's rules, where things draw, a board
// kept in step with its file, the plugin's parts, and the pane under a hand.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";
import { inlineForkImports } from "./inline-fork-imports.ts";

const dir = new URL("../../defaults/mods/astrolabe-studio/", import.meta.url);
const load = (file: string) => import(new URL(file, dir).href);
const core = await load("core-board.js");
// The core's answers as the board they leave: the same one when an edit is refused.
const left = (edit: any) => (board: any, ...args: any[]) => edit(board, ...args).board ?? board;
const B = { ...core, ...await load("board.js"), moveAll: left(core.moveAll), arrange: left(core.arrange), move: left((b: any, id: string, dx: number, dy: number) => core.moveAll(b, [id], dx * 4, dy * 4)) }, P = await load("plan.js"), F = await load("files.js"), G = await load("plugin.js"), S = await load("suggest.js"), L = await load("live.js");
const part = (id: string) => B.partOf(id);
const seeded = () => { let n = 7; return () => (n = (n * 16807) % 2147483647) / 2147483647; };

// idea → spec → merge on one row, and a loop box round the first two.
function sample() {
  const node = (id: string, x: number, y: number, more = {}) => ({ id, kind: "step", label: id, state: "idle", x, y, ...more });
  return { ...B.newBoard("b", "Build loop"),
    nodes: [node("loop", 0, 0, { kind: "loop", w: 2, h: 2 }), node("idea", 0, 1), node("spec", 1, 1), node("merge", 3, 1)],
    links: [{ id: "l1", from: "idea", to: "spec", verb: "hands-to" }, { id: "l2", from: "spec", to: "merge", verb: "blocks", label: "for now" }, { id: "l3", from: "spec", to: "idea" }] };
}

test("board: every part that ships has its picture, and none names a private part", async () => {
  const icons = new Set(await readdir(new URL("icons/", dir)));
  for (const p of [...B.PARTS, part("no-such-kind")]) expect(icons.has(p.icon.split("/").pop()), p.icon).toBe(true);
  for (const [family] of B.FAMILIES) for (const f of [`tile-${family}.svg`, `family-${family}.svg`]) expect(icons.has(f), f).toBe(true);
  expect(B.PARTS.some((p: any) => p.family === "estate")).toBe(false);
});

test("board: the file is sorted, escaped JSON that says what each box holds, and reads back the same", () => {
  const text = B.boardText({ ...sample(), board: { archived: false, id: "b", title: "Café 🚀" } });
  expect(text).toContain('"title": "Caf\\u00e9 \\ud83d\\ude80"');
  expect(text.endsWith("}")).toBe(true);
  const raw = JSON.parse(text);
  expect(Object.keys(raw)).toEqual(["board", "links", "nodes", "questions", "schema", "statuses"]);
  expect(raw.nodes.map((n: any) => [n.id, n.inside, n.contains])).toEqual([["idea", "loop", undefined], ["loop", undefined, ["idea", "spec"]], ["merge", undefined, undefined], ["spec", "loop", undefined]]);
  expect(B.boardText(B.readBoard(text).board)).toBe(text);
});

test("board: fields the pane doesn't draw survive an edit", () => {
  const raw = { ...sample(), later: { a: 1 }, questions: [{ id: "q", text: "Why?", askedBy: "claude" }] };
  (raw.nodes[1] as any).ref = "a/b.md";
  const { board } = B.readBoard(JSON.stringify(raw));
  const out = JSON.parse(B.boardText(B.setNode(board, "idea", { label: "New" })));
  expect(out.later).toEqual({ a: 1 });
  expect(out.questions).toHaveLength(1);
  expect(out.nodes.find((n: any) => n.id === "idea")).toMatchObject({ label: "New", ref: "a/b.md" });
});

test("board: a file that isn't a board says why, and never opens half read", () => {
  const bad = (change: any) => B.readBoard(JSON.stringify({ ...sample(), ...change })).error;
  expect(B.readBoard("{").error).toContain("JSON");
  expect(B.readBoard("[]").error).toContain("isn't a diagram file");
  expect(bad({ schema: 2 })).toContain("another version");
  expect(bad({ board: { id: "../x" } })).toContain("no usable id");
  expect(bad({ nodes: {} })).toContain("aren't a list");
  expect(bad({ nodes: [null] })).toContain("no usable id");
  expect(bad({ links: [{ id: "a" }, { id: "a" }] })).toContain("share the id");
  expect(bad({ nodes: Array.from({ length: 301 }, (_v, i) => ({ id: `n${i}` })) })).toContain("more than");
  // A part with no place, or a wire to nowhere, is kept and not drawn.
  const { board } = B.readBoard(JSON.stringify({ ...sample(), nodes: [{ id: "a", kind: 5, x: "1", y: 0 }], links: [{ id: "l", from: "a", to: "gone" }] }));
  expect([B.unplaced(board), P.wires(board), P.hit(board, 75, 62)]).toEqual([1, [], null]);
  expect(part(board.nodes[0].kind).id).toBe("unknown");
});

test("board: ids, names and labels", () => {
  expect(B.boardId("  Café: the Loop! ", new Set(["cafe-the-loop"]))).toBe("cafe-the-loop-2");
  expect(B.boardId("🚀", new Set())).toBe("board");
  expect(B.twoLines("Ground it in the estate")).toEqual(["Ground it in the", "estate"]);
  expect(B.twoLines("one two three four five six seven eight nine ten").length).toBe(2);
  expect(B.tidy("a\u202e\n b")).toBe("a b");
});

test("board: parts and wires are added once, beside what is there", () => {
  const b = sample(), made = B.addPart(b, part("gate"), { x: 1, y: 1 }, "spec", seeded());
  const added = made.board.nodes.find((n: any) => n.id === made.id);
  expect([added.kind, added.label, added.x, added.y]).toEqual(["gate", "Sign-off gate", 2, 1]);
  expect(made.board.links.at(-1)).toMatchObject({ from: "spec", to: made.id, verb: "hands-to" });
  expect(b.nodes).toHaveLength(4);
  expect(B.addLink(b, "idea", "spec")).toBeNull();
  expect(B.addLink(b, "idea", "idea")).toBeNull();
  expect(B.addPart({ ...b, nodes: Array.from({ length: 300 }, (_v, i) => ({ id: `n${i}`, x: i, y: 0 })) }, part("step"), { x: 0, y: 5 })).toBeNull();
});

test("board: a box moves with what it holds, a part never lands on another", () => {
  const b = sample(), at = (board: any, id: string) => { const n = board.nodes.find((v: any) => v.id === id); return [n.x, n.y]; };
  const moved = B.move(b, "loop", 0, 3);
  expect(["loop", "idea", "spec", "merge"].map((id) => at(moved, id))).toEqual([[0, 3], [0, 4], [1, 4], [3, 1]]);
  expect(B.move(b, "idea", 1, 0)).toBe(b);
  expect(B.move(b, "loop", 2, 0)).toBe(b); // spec would land on merge
  expect(B.move(b, "idea", -20000, 0)).toBe(b);
  expect(B.resize(b, "loop", 40, 0.2).nodes[0]).toMatchObject({ w: 12, h: 1 });
  expect(B.resize(b, "loop", 2, 2)).toBe(b);
});

test("board: removing a part takes its wires; removing a box leaves what it held", () => {
  const b = B.remove(sample(), "spec");
  expect([b.nodes.map((n: any) => n.id), b.links]).toEqual([["loop", "idea", "merge"], []]);
  expect(B.remove(sample(), "loop").nodes).toHaveLength(3);
  expect(B.remove(sample(), "l1").links.map((l: any) => l.id)).toEqual(["l2", "l3"]);
});

test("plan: wires run ahead, side by side when they go both ways, and around a part in the way", () => {
  const b = sample(), way = (id: string, board = b) => P.wires(board).find((w: any) => w.link.id === id), ys = (w: any) => w.steps.flatMap((s: any) => s.slice(1).filter((_v: any, i: number) => i % 2));
  expect([way("l1").steps[0][1], way("l1").steps.at(-1).at(-2)].map(Math.round)).toEqual([111, 189]); // from edge to edge
  expect(way("l1").mid[1]).not.toBe(way("l3").mid[1]);
  expect(way("l3").steps[0][1]).toBeGreaterThan(way("l3").steps.at(-1).at(-2)); // back, not over the top
  const over = way("over", { ...b, links: [{ id: "over", from: "idea", to: "merge" }] });
  expect(Math.min(...ys(over))).toBeLessThan(218 - P.PART.half); // clear of the part between
  // Once worked out they are kept, and a drag moves only what it holds.
  expect(P.wires(b)[0]).toBe(P.wires(b)[0]);
  const held = P.wires(b, { ids: new Set(["idea"]), dx: 0, dy: -40 }).find((w: any) => w.link.id === "l1");
  expect(held.steps[0][2]).toBeLessThan(way("l1").steps[0][2]);
});

test("plan: tidying lays the board out once, keeps every part in its box, and clears the box's name", () => {
  const node = (id: string, x: number, y: number, more = {}) => ({ id, kind: "step", label: id, state: "idle", x, y, ...more });
  const board = { ...sample(), nodes: [node("box", 1, 0, { w: 4, h: 3 }), node("a", 3, 2), node("b", 1, 0), node("out", 0, 4)], links: [{ id: "1", from: "a", to: "b" }, { id: "2", from: "b", to: "out" }] };
  const made = P.tidied(board, null, 900, 600), at = (id: string) => P.placeOf(made.board.nodes.find((n: any) => n.id === id));
  expect(core.within(made.board, "box").sort()).toEqual(["a", "b"]);
  expect(at("a").x).toBeLessThan(at("b").x);
  expect(at("b").x).toBeLessThan(at("out").x);
  expect(at("a").y - P.PART.half).toBeGreaterThan(at("box").y + P.BOX_HEAD);
  expect(P.tidied(made.board, null, 900, 600).board).toBe(made.board);
  expect(board.nodes[1]).toEqual(node("a", 3, 2)); // the board it was given stays as it was
  // Picked parts move about their own middle, and nothing else does.
  const some = P.tidied(board, ["box"], 900, 600).board;
  expect(some.nodes.find((n: any) => n.id === "out")).toEqual(board.nodes[3]);
  expect(P.tidied(board, ["a"], 900, 600).board).toBe(board);
});

test("plan: parts picked in two boxes are tidied each in their own", () => {
  const node = (id: string, x: number, y: number, more = {}) => ({ id, kind: "step", label: id, state: "idle", x, y, ...more });
  const board = { ...sample(), nodes: [node("A", 0, 0, { w: 8, h: 8 }), node("a1", 3, 3), node("a2", 1, 6), node("B", 20, 0, { w: 8, h: 8 }), node("b1", 23, 4)], links: [{ id: "1", from: "a1", to: "b1" }, { id: "2", from: "a1", to: "a2" }] };
  const made = P.tidied(board, ["a1", "a2", "b1"], 900, 600).board;
  expect([core.within(made, "A").sort(), core.within(made, "B")]).toEqual([["a1", "a2"], ["b1"]]);
  expect(made).not.toBe(board);
  expect(made.nodes[4]).toEqual(board.nodes[4]); // alone in its box
  expect(P.tidied(board, ["a1", "b1"], 900, 600)).toEqual({ error: "apart" });
  // A box that has to give way a little doesn't stop the other, nor move it.
  const tight = { ...board, nodes: [node("A", 0, 0, { w: 4, h: 5 }), node("a0", 0, 0), node("a1", 2, 0), node("B", 6, 0, { w: 4, h: 3 }), node("b0", 9, 1), node("b1", 7, 2), node("b2", 9, 0)], links: [["a0", "a1"], ["b0", "b1"], ["b1", "b2"]].map(([from, to]) => ({ id: from, from, to })) };
  const only = (ids: string[]) => P.tidied(tight, ids, 900, 600).board.nodes.filter((n: any) => ids.includes(n.id));
  expect(only(["a0", "a1", "b0", "b1", "b2"])).toEqual([...only(["a0", "a1"]), ...only(["b0", "b1", "b2"])]);
});

test("plan: bending one wire on a busy board leaves the others as they were drawn", () => {
  const nodes = Array.from({ length: 60 }, (_v, i) => ({ id: `n${i}`, kind: "step", label: "x", state: "idle", x: i % 10, y: Math.floor(i / 10) })), links = Array.from({ length: 59 }, (_v, i) => ({ id: `l${i}`, from: `n${i}`, to: `n${i + 1}` }));
  const board = { ...sample(), nodes, links }, before = P.wires(board), after = P.wires({ ...board, links: links.map((l, i) => (i === 3 ? { ...l, bend: 4 } : l)) }, null, board);
  expect(after).toHaveLength(59);
  expect(after.filter((w: any, i: number) => w !== before[i]).map((w: any) => w.link.id)).toEqual(["l3"]);
  const held = P.wires(board, { ids: new Set(["n5"]), dx: 9, dy: 0 });
  expect(held.filter((w: any, i: number) => w !== before[i]).map((w: any) => w.link.id)).toEqual(["l4", "l5"]);
});

test("plan: a pulled wire's middle goes the way of the hand", () => {
  for (const [from, to] of [[[0, 3], [5, 0]], [[0, 0], [1, 4]], [[0, 0], [4, 1]]]) for (const route of ["curved", "straight", "elbow"]) for (const bend of [0, 2]) {
    const nodes = [from, to].map(([x, y], i) => ({ id: `n${i}`, kind: "step", label: "x", state: "idle", x, y })), way = (b: number) => P.wires({ ...sample(), nodes, links: [{ id: "l", from: "n0", to: "n1", route, bend: b || undefined }] })[0];
    const w = way(bend), next = way(P.bendBy(w, 80, 80, 8)), moved = [0, 1].map((i) => Math.round(next.mid[i] - w.mid[i]));
    expect(moved).toEqual(w.axis === "x" ? [75, 0] : w.axis === "y" ? [0, 78] : [0, 0]);
  }
});

test("plan: a press finds the port, the part, the wire and the box's heading, in that order", () => {
  const b = sample(), at = (x: number, y: number, more = {}) => { const h = P.hit(b, x, y, more); return h && `${h.type} ${h.id}`; };
  expect(at(75, 218)).toBe("part idea");
  expect(at(114, 218)).toBe("part idea");
  expect(at(114, 218, { showPort: new Set(["idea"]) })).toBe("port idea");
  expect(at(150, 208)).toBe("wire l1");
  expect(at(60, 50)).toBe("box loop");
  expect(at(150, 100)).toBeNull(); // inside the box: the board pans
  expect(at(296, 312, { showPort: new Set(["loop"]) })).toBe("grip loop");
  expect([P.dropAt(b, 500, 200), P.dropAt(b, 340, 500)]).toEqual(["merge", null]);
});

test("plan: the whole board fits clear of the tray, zoom holds the pointer, and a hidden part comes into view", () => {
  const b = sample(), v = P.fit(b, 700, 500);
  for (const n of b.nodes) { const p = P.placeOf(n), y = (p.y + (p.box ? p.h : 86)) * v.s + v.y; expect(p.x * v.s + v.x).toBeGreaterThan(0); expect(y).toBeLessThan(500 - 72); }
  const z = P.zoomAt(v, 1.3, 200, 100);
  expect((200 - z.x) / z.s).toBeCloseTo((200 - v.x) / v.s, 6);
  expect(P.zoomAt(v, 100, 0, 0).s).toBe(2);
  expect(P.reveal(v, b.nodes[1], 700, 500)).toBe(v);
  const far = P.reveal({ x: 0, y: 0, s: 1 }, { id: "x", x: 20, y: 9 }, 700, 500);
  expect(20 * 150 + 75 + far.x).toBeLessThan(700);
  expect(P.fit(B.newBoard("e", "E"), 700, 500).s).toBe(1);
});

// ---- files ----

function disk(files: Record<string, string | null> = {}) {
  const d = { files, writes: 0, fail: null as string | null, before: null as null | (() => void),
    read: async (p: string) => d.files[p] ?? null,
    list: async () => Object.keys(d.files).map((p) => p.split("/").pop()!),
    write: async (p: string, text: string, was: string | null) => {
      d.before?.(); d.before = null;
      if (d.fail) throw new Error(d.fail);
      if ((d.files[p] ?? null) !== was) throw new Error("The file changed outside Herdr.");
      d.writes++; d.files[p] = text;
    } };
  return d;
}
const open = async (d: any) => { const o = new F.OpenBoard(d, "/s", "b", () => {}); await o.load(); return o; };

test("files: the list names boards by title and leaves other files alone", async () => {
  const d = disk({ "/s/b.json": B.boardText(sample()), "/s/a.json": "{", "/s/b.suggest.json": "{}", "/s/notes.txt": "" });
  expect(await F.listBoards(d, "/s")).toEqual([{ file: "a", title: "a", archived: false }, { file: "b", title: "Build loop", archived: false }]);
});

test("files: every edit saves, and undo and redo save too", async () => {
  const d = disk({ "/s/b.json": B.boardText(sample()) }), o = await open(d), title = () => JSON.parse(d.files["/s/b.json"]!).board.title;
  expect(o.edit(o.board)).toBe(false);
  o.edit(B.setBoard(o.board, { title: "One" })); o.edit(B.setBoard(o.board, { title: "Two" }));
  await o.saving;
  expect([title(), o.dirty]).toEqual(["Two", false]);
  o.undo(); await o.saving; expect(title()).toBe("One");
  o.undo(); o.redo(); await o.saving; expect(title()).toBe("One");
  o.edit(B.setBoard(o.board, { title: "Three" })); expect(o.redo()).toBe(false);
});

test("files: a change from elsewhere comes in as a step to undo; half a file doesn't", async () => {
  const d = disk({ "/s/b.json": B.boardText(sample()) }), o = await open(d);
  d.files["/s/b.json"] = B.boardText(B.setBoard(sample(), { title: "Theirs" }));
  await o.load();
  expect(o.board.board.title).toBe("Theirs");
  d.files["/s/b.json"] = '{"schema"'; await o.load();
  expect([o.board.board.title, Boolean(o.problem)]).toEqual(["Theirs", true]);
  d.files["/s/b.json"] = o.disk; o.undo(); await o.saving;
  expect(JSON.parse(d.files["/s/b.json"]!).board.title).toBe("Build loop");
});

test("files: an edit that would run over someone else's waits for a choice, and either one loses nothing", async () => {
  for (const keep of [true, false]) {
    const d = disk({ "/s/b.json": B.boardText(sample()) }), o = await open(d);
    d.before = () => { d.files["/s/b.json"] = B.boardText(B.setBoard(sample(), { title: "Theirs" })); };
    o.edit(B.setBoard(o.board, { title: "Mine" })); await o.saving;
    expect([o.board.board.title, o.clash !== null, JSON.parse(d.files["/s/b.json"]!).board.title]).toEqual(["Mine", true, "Theirs"]);
    if (keep) await o.keepMine(); else o.useTheirs();
    expect([o.clash, o.board.board.title]).toEqual([null, keep ? "Mine" : "Theirs"]);
    if (!keep) { o.undo(); await o.saving; }
    expect(JSON.parse(d.files["/s/b.json"]!).board.title).toBe("Mine");
  }
});

test("files: a failed save keeps the edit and can be tried again; a deleted file is written again", async () => {
  const d = disk({ "/s/b.json": B.boardText(sample()) }), o = await open(d);
  d.fail = "No space left on device"; o.edit(B.setBoard(o.board, { title: "Mine" })); await o.saving;
  expect([o.failed, o.board.board.title]).toEqual(["No space left on device", "Mine"]);
  d.fail = null; await o.save(); expect(JSON.parse(d.files["/s/b.json"]!).board.title).toBe("Mine");
  delete d.files["/s/b.json"]; o.edit(B.setBoard(o.board, { title: "Again" })); await o.saving;
  expect(JSON.parse(d.files["/s/b.json"]!).board.title).toBe("Again");
});

// ---- the plugin ----

test("plugin: its extra parts come in one color; a picture that isn't plain shapes stays out", () => {
  const svg = "<rect x='6' fill='var(--studio-estate-tile)' stroke='var(--studio-estate-fg)'/><g class='glyph' fill='none'><path d='M1 2'/></g><desc>a shed</desc>";
  const icons = { shed: { family: "estate", label: "Shed", svg }, skill: { family: "construct", label: "Skill", svg }, bad: { family: "estate", label: "Bad", svg: "<image href='x'/>" }, "../up": { family: "estate", label: "Up", svg }, odd: { family: "none", label: "Odd", svg }, ask: { family: "needs-you", label: "Ask", svg } };
  const parts = G.pluginParts(JSON.stringify(icons), "f");
  expect(parts.map((p: any) => [p.id, p.family, p.icon])).toEqual([["shed", "estate", "f/part-shed.svg"], ["ask", "needs", "f/part-ask.svg"]]);
  expect(parts[0].svg).toContain("<rect x='6' fill='none' stroke='#000'/><g fill='none'>");
  expect(G.pluginParts("nope", "f")).toEqual([]);
  expect(G.iconsPath(JSON.stringify({ plugins: { "cadence-studio@market": [{ installPath: "/p/1" }] } }))).toBe("/p/1/skills/studio/assets/icons.json");
  for (const text of ["", "{}", '{"plugins":{"cadence-studio@m":[{"installPath":"rel"}]}}']) expect(G.iconsPath(text)).toBeNull();
});

// ---- the pane ----

const THEME = { background: "#111111", foreground: "#eeeeee", dim: "#888888", muted: "#999999", border: "#333333", input: "#444444", hover: "#222222", raised: "#2a2a2a", chrome: "#0a0a0a", accent: "#4488ff", blocked: "#ff8888", ansi6: "#66cccc" };

// The agents the pane sees, and what it sent them.
const crew: { agents: any[]; sent: string[][]; out: any; wait?: Promise<void>; ran: any[]; onRun?: () => void } = { ran: [], agents: [], sent: [], out: { code: 0, stdout: "", stderr: "" } };
async function pane(files: Record<string, string> = { "/h/astrolabe/studio/boards/b.json": B.boardText(sample()) }) {
  const source = (await inlineForkImports(await readFile(new URL("main.js", dir), "utf8"), dir)).replace(/^import \{[^}]*\} from "[^"]+";/gm, "").replace("export default class", "class");
  const d = disk(files), words: string[] = [], on = new Map<string, any>(), stored: Record<string, string> = {};
  const el = (): any => {
    let id = "";
    const self: any = new Proxy(() => {}, { get: (_t, k) => {
      if (k === "then" || typeof k !== "string") return undefined;
      if (k === "when") return (c: unknown, f: (e: any) => any) => { if (c) f(self); return self; };
      if (k === "id") return (x: string) => { id = x; return self; };
      if (k === "child") return (x: unknown) => { if (typeof x === "string") words.push(x); return self; };
      if (k.startsWith("on_")) return (...a: any[]) => { on.set(`${id} ${k}`, a.at(-1)); return self; };
      return () => self;
    } });
    return self;
  };
  const jobs: Promise<unknown>[] = [];
  const cx: any = { clip: undefined as string | undefined, read_from_clipboard: () => cx.clip, write_to_clipboard: (text: string) => { cx.clip = text; }, notify() {}, stop_propagation() {}, focus_handle: () => ({ focus() {} }), spawn: (f: any) => { jobs.push(Promise.resolve(f(cx))); }, sleep: async () => {}, timer: { after: (_ms: number, done: unknown) => { if (typeof done !== "function") throw new Error("Error converting from js 'undefined' into type 'function'"); }, every() {} } };
  const input = { new: ({ value = "" }: any) => { const s: any = { text: value, on() {}, focus() {}, value: () => s.text, set_value: (v: string) => { s.text = v; } }; return s; } };
  const path: any = new Proxy({}, { get: () => () => path });
  const env: Record<string, unknown> = {
    View: class {}, div: el, svg: el, v_flex: el, h_flex: el, Input: { new: el }, InputState: input, PathBuilder: path, appHome: () => "/h", home: () => "/u", checking: () => false,
    exec: async () => ({ code: 0, stdout: Object.keys(d.files).join("\0"), stderr: "" }), focused: () => ({ space: "s1", tab: "t1" }), props: () => ({}), agents: () => crew.agents, terminals: () => crew.agents.map((a) => ({ address: a.address, labels: a.labels })), spaces: () => [{ id: "s1", machine: null }, { id: "far", machine: "m1" }], run: (...args: any[]) => { crew.ran.push(args); crew.onRun?.(); }, hc: async (args: string[]) => { crew.sent.push(args); await crew.wait; return crew.out; }, readTextFile: (p: string) => d.read(p), writeTextFile: (p: string, text: string, was: string | null) => d.write(p, text, was), settings: () => ({ zoom: 1 }), shared: () => null,
    theme: () => THEME, watchFolder: () => new Promise(() => {}), window: () => ({ platform: "macos" }), localStorage: { getItem: (k: string) => stored[k] ?? null, setItem: (k: string, v: string) => { stored[k] = v; } },
  };
  (globalThis as any).window = { paint_path: el };
  const Studio = new Function(...Object.keys(env), `${source}; return Studio;`)(...Object.values(env));
  const view = new Studio();
  view.init({}, cx);
  for (let i = 0; i < 20; i++) await Promise.resolve();
  await new Promise((done) => setTimeout(done, 0));
  view.size = { width: 900, height: 700 };
  const draw = () => { words.length = 0; on.clear(); view.render(cx); return words; };
  // Screen px of a board point, and a press dragged from one to another.
  const px = (x: number, y: number) => { const v = view.now(); return { x: x * v.s + v.x, y: y * v.s + v.y }; };
  const drag = (a: [number, number], b: [number, number] | null = null, click_count = 1, shift = false) => {
    const from = px(...a), to = b && px(...b);
    view.down({ local_position: from, click_count, modifiers: { shift } }, cx);
    if (to) { view.drag({ local_position: { x: from.x + 6, y: from.y }, pressed_button: "left" }, cx); view.drag({ local_position: to, pressed_button: "left" }, cx); }
    view.up(cx);
  };
  const press = (id: string) => { draw(); on.get(`${id} on_click`)({}, cx); };
  const key = (keystroke: string) => view.key({ keystroke }, cx);
  const file = async () => { await view.open.saving; return JSON.parse(d.files["/h/astrolabe/studio/boards/b.json"]!); };
  return { view, cx, d, draw, drag, press, key, file, on, stored };
}

test("pane: opens the board, draws it, and a drag moves a part by whole cells", async () => {
  const p = await pane();
  expect(p.draw()).toEqual(expect.arrayContaining(["Build loop", "idea", "spec", "merge", "for now"]));
  p.drag([75, 218], [75 + 20, 218 + 170]);
  expect((await p.file()).nodes.find((n: any) => n.id === "idea")).toMatchObject({ x: 0, y: 2 });
  p.press("studio-undo");
  expect((await p.file()).nodes.find((n: any) => n.id === "idea")).toMatchObject({ x: 0, y: 1 });
  p.drag([75, 218], [225, 218]); // onto spec: stays
  expect(p.view.open.past).toHaveLength(0);
});

test("pane: the knob wires one part to another, or to a new one picked for an empty cell", async () => {
  const p = await pane();
  p.drag([75, 218]);
  expect(p.view.sel).toBe("idea");
  p.drag([114, 218], [525, 218]);
  expect((await p.file()).links.some((l: any) => l.from === "idea" && l.to === "merge")).toBe(true);
  p.drag([525, 218]); p.drag([564, 218], [525, 530]);
  expect(p.view.menu).toMatchObject({ from: "merge", at: { x: 3, y: 3 } });
  p.press("studio-kind-end");
  const end = (await p.file()).nodes.find((n: any) => n.kind === "end");
  expect([end.x, end.y, p.view.sel]).toEqual([3, 3, end.id]);
  expect((await p.file()).links.some((l: any) => l.from === "merge" && l.to === end.id)).toBe(true);
});

test("pane: the card names a part, sets how it stands and deletes it; a wire's sets its verb", async () => {
  const p = await pane();
  p.drag([75, 218]);
  p.view.name.input.set_value("  Take an idea "); p.press("studio-state-waiting");
  expect((await p.file()).nodes.find((n: any) => n.id === "idea")).toMatchObject({ label: "Take an idea", state: "waiting" });
  p.view.name.input.set_value(""); p.view.commitName();
  expect(p.view.name.input.value()).toBe("Take an idea");
  p.key("delete");
  expect((await p.file()).nodes.map((n: any) => n.id)).toEqual(["loop", "merge", "spec"]);
  p.key("cmd-z");
  p.drag([400, 218]);
  expect(p.view.sel).toBe("l2");
  p.press("studio-verb-calls"); p.press("studio-flip");
  expect((await p.file()).links.find((l: any) => l.id === "l2")).toMatchObject({ verb: "calls", from: "merge", to: "spec" });
});

test("pane: the keys walk the parts, move one and let go", async () => {
  const p = await pane();
  p.key("tab"); expect(p.view.sel).toBe("loop");
  p.key("tab"); expect(p.view.sel).toBe("idea");
  p.key("down"); p.key("down");
  expect((await p.file()).nodes.find((n: any) => n.id === "idea").y).toBe(3);
  p.key("escape"); expect(p.view.sel).toBeNull();
  p.key("shift-tab"); expect(p.view.sel).toBe("idea");
});

test("pane: T tidies the whole board as one edit, and says so when there is nothing to do", async () => {
  const p = await pane();
  const before = p.view.board;
  p.key("t"); expect(p.view.board).not.toBe(before);
  const tidy = p.view.board;
  p.key("t"); expect(p.view.board).toBe(tidy); expect(p.view.said.text).toBe("Already tidy.");
  p.key("cmd-z"); expect(p.view.board).toEqual(before); expect(p.view.said).toBeNull();
  const back = p.view.board;
  p.view.gesture = { type: "pan" }; p.key("t"); expect(p.view.board).toBe(back); // not under a held part
});

test("pane: a double-click on an empty spot asks for a part there; a press let go outside does nothing", async () => {
  const p = await pane();
  p.drag([525, 530], null, 2);
  expect(p.view.menu).toMatchObject({ at: { x: 3, y: 3 } });
  p.key("escape");
  p.view.down({ local_position: { x: 0, y: 0 }, click_count: 1 }, p.cx);
  p.view.drag({ local_position: { x: 50, y: 0 }, pressed_button: undefined }, p.cx);
  expect(p.view.gesture).toBeNull();
});

test("pane: with no boards it offers one, and the new board is a file with its name ready to type", async () => {
  const p = await pane({});
  expect(p.draw()).toEqual(expect.arrayContaining(["Draw how the work goes", "New diagram"]));
  p.press("studio-first-action");
  await new Promise((done) => setTimeout(done, 0));
  expect(JSON.parse(p.d.files["/h/astrolabe/studio/boards/new-diagram.json"]!).board.title).toBe("New diagram");
  expect([p.view.menu, p.view.name.kind, p.stored.board]).toEqual(["boards", "board", "new-diagram"]);
  p.view.name.input.set_value("Build loop"); p.view.commitName(); await p.view.open.saving;
  expect(JSON.parse(p.d.files["/h/astrolabe/studio/boards/new-diagram.json"]!).board).toMatchObject({ id: "new-diagram", title: "Build loop" });
});

test("pane: a second new diagram has a title of its own", async () => {
  const p = await pane({});
  for (const title of ["New diagram", "New diagram 2"]) {
    p.view.create(p.cx); await new Promise((done) => setTimeout(done, 0));
    expect(p.view.open.board.board.title).toBe(title);
  }
});

// ---- what review found ----

test("board: an edit that changes nothing is no step; a wire needs both ends; a shrunk box makes room", () => {
  const b = sample();
  expect(B.setNode(b, "idea", { label: "idea" })).toBe(b);
  expect(B.setBoard(b, { title: b.board.title })).toBe(b);
  expect(B.addLink(b, "gone", "idea")).toBeNull();
  const small = B.resize(B.setNode(b, "idea", { x: 0, y: 0 }), "loop", 1, 1), loop = small.nodes.find((n: any) => n.id === "loop");
  expect([loop.x, loop.y]).not.toEqual([0, 0]);
  const twin = B.setNode(b, "idea", { id: "l2" });
  expect(B.remove(twin, "l2").links.some((l: any) => l.id === "l2")).toBe(true);
  expect(B.tidy("x".repeat(1e6), 20)).toHaveLength(20);
});

test("files: a save during a slow read wins over what was read", async () => {
  const d = disk({ "/s/b.json": B.boardText(sample()) }), o = await open(d);
  o.edit(B.setBoard(o.board, { title: "One" })); await o.saving;
  let go = () => {};
  const read = d.read, old = d.files["/s/b.json"]!;
  d.read = () => new Promise((done) => { go = () => done(old); });
  const loading = o.load();
  d.read = read;
  o.edit(B.setBoard(o.board, { title: "Two" })); await o.saving;
  go(); await loading;
  expect([o.board.board.title, o.past.length]).toEqual(["Two", 2]);
});

test("files: the new one is the newest one, a mended file clears its warning, and a board that can't be written says so", async () => {
  const d = disk({ "/s/b.json": B.boardText(sample()) }), o = await open(d), theirs = (title: string) => { d.files["/s/b.json"] = B.boardText(B.setBoard(sample(), { title })); };
  theirs("T1"); o.edit(B.setBoard(o.board, { title: "Mine" })); await o.saving;
  expect(o.unsaved).toBe(true);
  theirs("T2"); await o.useTheirs();
  expect([o.board.board.title, o.unsaved]).toEqual(["T2", false]);
  const good = d.files["/s/b.json"]!;
  d.files["/s/b.json"] = "{"; await o.load(); expect(o.problem).toBeTruthy();
  d.files["/s/b.json"] = good; await o.load(); expect(o.problem).toBeNull();
  const loop: any = {}; loop.self = loop;
  o.edit({ ...o.board, odd: loop }); await o.saving;
  expect([Boolean(o.failed), o.unsaved]).toEqual([true, true]);
});

test("plugin: a picture may only use plain attributes", () => {
  const made = (svg: string) => G.pluginParts(JSON.stringify({ shed: { family: "estate", label: "Shed", svg } }), "f").length;
  expect(["<rect x='1'/>", "<rect onload='x'/>", "<rect style='a'/>", "<rect fill='url(http://x)'/>"].map(made)).toEqual([1, 0, 0, 0]);
});

test("pane: a board with an unsaved edit isn't left behind", async () => {
  const at = "/h/astrolabe/studio/boards/", p = await pane({ [`${at}b.json`]: B.boardText(sample()), [`${at}c.json`]: B.boardText(B.newBoard("c", "Other")) });
  p.d.fail = "No space left on device";
  p.drag([75, 218], [75, 218 + 160]); await p.view.open.saving;
  expect(await p.view.show("c", p.cx)).toBe(false);
  expect(p.view.open.file).toBe("b");
  expect(p.draw()).toContain("Not saved: No space left on device");
  p.d.fail = null; await p.view.open.save();
  expect(await p.view.show("c", p.cx)).toBe(true);
});

test("pane: scrolling while a part is held drops it under the pointer", async () => {
  const p = await pane(), s = p.view.now().s, from = { x: 75 * s + p.view.now().x, y: 218 * s + p.view.now().y };
  p.view.down({ local_position: from, click_count: 1 }, p.cx);
  p.view.drag({ local_position: { x: from.x + 6, y: from.y }, pressed_button: "left" }, p.cx);
  p.view.scroll({ local_position: from, delta: { x: 0, y: -2 * 156 * s } }, p.cx);
  p.view.up(p.cx);
  expect((await p.file()).nodes.find((n: any) => n.id === "idea")).toMatchObject({ x: 0, y: 3 });
});

test("pane: a change from elsewhere reaches the name field, and lets go of a part that went", async () => {
  const p = await pane(), path = "/h/astrolabe/studio/boards/b.json";
  p.drag([75, 218]);
  p.d.files[path] = B.boardText(B.setNode(sample(), "idea", { label: "Theirs" })); await p.view.open.load();
  expect(p.view.name.input.value()).toBe("Theirs");
  p.view.down({ local_position: { x: 75 * p.view.now().s + p.view.now().x, y: 218 * p.view.now().s + p.view.now().y }, click_count: 1 }, p.cx);
  expect(p.view.gesture.id).toBe("idea");
  p.d.files[path] = B.boardText(B.remove(sample(), "idea")); await p.view.open.load();
  expect([p.view.gesture, p.view.sel, p.view.name]).toEqual([null, null, null]);
  p.draw();
});

test("pane: a part called board is named as a part, and undo closes the picker", async () => {
  const b = sample(), path = "/h/astrolabe/studio/boards/b.json";
  const p = await pane({ [path]: B.boardText({ ...b, nodes: b.nodes.map((n: any) => (n.id === "idea" ? { ...n, id: "board" } : n)), links: [] }) });
  p.drag([75, 218]); p.view.name.input.set_value("Renamed"); p.view.commitName();
  const saved = await p.file();
  expect([saved.board.title, saved.nodes.find((n: any) => n.id === "board").label]).toEqual(["Build loop", "Renamed"]);
  p.press("studio-next"); expect(p.view.menu.from).toBe("board");
  p.press("studio-undo"); expect(p.view.menu).toBeNull();
});

test("pane: a name another pane took is not asked for twice", async () => {
  const p = await pane({}), at = "/h/astrolabe/studio/boards/";
  p.d.files[`${at}new-diagram.json`] = B.boardText(B.newBoard("new-diagram", "New diagram"));
  p.press("studio-first-action"); await new Promise((done) => setTimeout(done, 5));
  expect([p.view.open.file, p.view.trouble]).toEqual(["new-diagram-2", null]);
});

test("pane: a verb nobody knows draws as a plain wire", async () => {
  const b = sample(), p = await pane({ "/h/astrolabe/studio/boards/b.json": B.boardText({ ...b, links: b.links.map((l: any) => ({ ...l, verb: "constructor" })) }) });
  p.view.pick("l1"); p.draw();
  p.view.pick("l2"); expect(p.draw().length).toBeGreaterThan(3);
});

test("board: half an emoji never reaches the screen, and an odd schema says so", () => {
  expect(B.tidy("Ship \ud83d")).toBe("Ship");
  expect(B.tidy(`a${" ".repeat(318)}😀x`, 40).isWellFormed()).toBe(true);
  expect(B.readBoard('{"schema":{"toString":1},"board":{"id":"x"}}').error).toContain("another version");
});

test("files: an edit made while a failed write is looked into is kept, and a failed one can be let go", async () => {
  const d = disk({ "/s/b.json": B.boardText(sample()) }), o = await open(d), write = d.write, read = d.read;
  d.write = async (p: string, text: string) => { d.files[p] = text; throw new Error("odd"); };
  d.read = async (p: string) => { d.read = read; d.write = write; const text = await read(p); o.edit(B.setBoard(o.board, { title: "Two" })); return text; };
  o.edit(B.setBoard(o.board, { title: "One" })); await o.saving;
  expect([JSON.parse(d.files["/s/b.json"]!).board.title, o.unsaved]).toEqual(["Two", false]);
  d.fail = "No space"; o.edit(B.setBoard(o.board, { title: "Three" })); await o.saving;
  await o.useTheirs();
  expect([o.board.board.title, o.unsaved, o.failed]).toEqual(["Two", false, null]);
});

test("files: of two reads at once, the later one counts", async () => {
  const d = disk({ "/s/b.json": B.boardText(sample()) }), o = await open(d), read = d.read, text = (title: string) => B.boardText(B.setBoard(sample(), { title }));
  let first = (_t: string) => {};
  d.read = () => new Promise((done) => { first = done; });
  const slow = o.load(); d.read = read;
  d.files["/s/b.json"] = text("T3"); await o.load();
  first(text("T2")); await slow;
  expect(o.board.board.title).toBe("T3");
});

test("pane: undoing a name typed with a stray space puts the old one back in the field", async () => {
  const p = await pane();
  p.drag([75, 218]); p.view.name.input.set_value("Take "); p.view.commitName(); p.press("studio-undo");
  expect(p.view.name.input.value()).toBe("idea");
  p.view.name.input.set_value("Take"); p.view.commitName();
  expect((await p.file()).nodes.find((n: any) => n.id === "idea").label).toBe("Take");
});

test("pane: a name typed for one board never lands on another; making a board that fails says why", async () => {
  const at = "/h/astrolabe/studio/boards/", p = await pane({ [`${at}b.json`]: B.boardText(sample()), [`${at}c.json`]: B.boardText(B.newBoard("c", "Other")) });
  p.view.openBoards(p.cx); p.view.name.input.set_value("Renamed");
  const going = p.view.show("c", p.cx); p.view.name.input.set_value("Renamed more"); await going;
  p.view.commitName(); await p.view.open.saving;
  expect([p.view.name, JSON.parse(p.d.files[`${at}c.json`]!).board.title]).toEqual([null, "Other"]);
  const q = await pane({}); q.d.fail = "No space";
  q.press("studio-first-action"); await new Promise((done) => setTimeout(done, 5));
  expect(q.view.trouble).toContain("No space");
});

test("pane: a part moved elsewhere while it is held is let go", async () => {
  const p = await pane(), v = p.view.now();
  p.view.down({ local_position: { x: 75 * v.s + v.x, y: 218 * v.s + v.y }, click_count: 1 }, p.cx);
  p.d.files["/h/astrolabe/studio/boards/b.json"] = B.boardText(B.move(sample(), "idea", 0, 3)); await p.view.open.load();
  expect(p.view.gesture).toBeNull();
});

// ---- beside an agent ----

const HINTS = { suggestions: [
  { id: "s1", title: "Add your sign-off?", why: "Nothing stops it.", part: { kind: "gate", label: "Your sign-off" }, between: ["spec", "merge"] },
  { id: "s2", wire: { from: "idea", to: "merge", verb: "blocks" } },
  { id: "bad id!", part: { kind: "gate" } }, { id: "s4", wire: { from: "idea", to: "gone" } }, { id: "s5", wire: { from: "idea", to: "spec" } }, null, { id: "s1", part: { kind: "end" } },
] };

test("suggest: only what the board can take, each at a free cell", () => {
  const b = sample(), hints = S.readHints(JSON.stringify(HINTS), b);
  expect(hints.map((h: any) => [h.id, h.title])).toEqual([["s1", "Add your sign-off?"], ["s2", "Add this wire?"]]);
  expect(hints[0].at).toEqual({ x: 2, y: 1 });
  expect(S.readHints("{", b)).toBeNull();
  expect([S.readHints("[]", b), S.readHints("null", b), S.readHints('{"suggestions":{}}', b)]).toEqual([[], [], []]);
});

test("suggest: kept between two parts it takes their wire over; a kept wire keeps its verb", () => {
  const b = sample(), [gate, wire] = S.readHints(JSON.stringify(HINTS), b), kept = S.takeHint(b, gate, seeded());
  expect(kept.board.links.find((l: any) => l.id === "l2")).toMatchObject({ from: "spec", to: kept.id, verb: "blocks", label: "for now" });
  expect(kept.board.links.at(-1)).toMatchObject({ from: kept.id, to: "merge", verb: "hands-to" });
  const wired = S.takeHint(b, wire, seeded());
  expect(wired.board.links.at(-1)).toMatchObject({ from: "idea", to: "merge", verb: "blocks" });
  expect(JSON.parse(S.withoutHints(JSON.stringify(HINTS), new Set([gate.key]))).suggestions.some((s: any) => s?.title)).toBe(false);
});

const claude = (more = {}) => ({ address: "t9", tab: "t1", focused: false, title: "Retry backoff", program: { key: "claude", name: "Claude Code", agent: true }, app: "claude", status: "idle", since: 1, ...more });

test("suggest: a message goes only to an agent that waits for one, and names the file without quoting the board", () => {
  const why = (more: any) => S.sendRefusal(S.agentAt([claude(more)], more.address ?? "t9"));
  expect([why({}), why({ status: "done" })]).toEqual([null, null]);
  for (const more of [{ status: "working" }, { status: "blocked" }, { reason: "permission" }, { status: "unknown" }, { address: "mini/t9" }]) expect(why(more), JSON.stringify(more)).toBeTruthy();
  expect(S.sendRefusal(null)).toContain("no agent");
  const asked = S.sendText("/h/boards/b.json", "b");
  for (const says of ["/h/boards/b.suggest.json", "herdr-app shot", "ask me about it", "read it again"]) expect(asked).toContain(says);
  expect(L.startText("/h/boards/b.json", "b", "spec")).toContain("herdr-app shot");
  expect(S.besideAgent([claude({ address: "a" }), claude({ address: "b", focused: true }), claude({ address: "c", tab: "t2" })], "gone", "t1").terminal).toBe("b");
});

test("pane: Send saves the board, then asks the agent beside it", async () => {
  crew.agents = [claude()]; crew.sent = [];
  const p = await pane();
  expect(p.draw()).toContain("Send to Claude");
  p.press("studio-send"); await new Promise((done) => setTimeout(done, 0));
  expect(crew.sent.map((a) => a.slice(0, 2))).toEqual([["send", "t9"]]);
  expect(p.draw()).toContain("Sent to Retry backoff. It answers in its own pane.");
  crew.agents = [claude({ status: "working" })]; p.press("studio-send");
  expect(crew.sent).toHaveLength(1);
  p.d.fail = "No space"; crew.agents = [claude()]; p.view.edit(B.setBoard(p.view.board, { title: "x" }), p.cx); p.press("studio-send"); await new Promise((done) => setTimeout(done, 0));
  expect(crew.sent).toHaveLength(1);
  crew.agents = [];
  expect(p.draw()).not.toContain("Send to Claude");
});

test("pane: a suggestion waits on the board; Add it is one step to undo, Skip it takes it away", async () => {
  const at = "/h/astrolabe/studio/boards/", p = await pane({ [`${at}b.json`]: B.boardText(sample()), [`${at}b.suggest.json`]: JSON.stringify(HINTS) });
  expect(p.draw()).toEqual(expect.arrayContaining(["Add your sign-off?", "Nothing stops it.", "Suggested", "1 more"]));
  p.press("studio-keep"); await new Promise((done) => setTimeout(done, 0));
  expect((await p.file()).nodes.some((n: any) => n.kind === "gate")).toBe(true);
  expect(JSON.parse(p.d.files[`${at}b.suggest.json`]!).suggestions.some((s: any) => s?.title)).toBe(false);
  p.press("studio-undo");
  expect((await p.file()).nodes.some((n: any) => n.kind === "gate")).toBe(false);
  p.press("studio-drop"); // the second click of a double-click
  expect(p.view.hints.some((h: any) => h.id === "s2")).toBe(true);
  for (const id of ["s1", "s2"]) { p.view.answeredAt = 0; const h = p.view.hints.find((v: any) => v.id === id); if (h) p.view.answer(h, false, p.cx); }
  await new Promise((done) => setTimeout(done, 0));
  expect(p.view.hints).toEqual([]);
  expect(p.draw()).not.toContain("Add it");
});

test("suggest: one that can't stand on this board is left out, and no two share a cell", () => {
  const b = sample(), gate = (id: string, more = {}) => ({ id, part: { kind: "gate" }, between: ["spec", "merge"], ...more }), read = (list: any[], board = b) => S.readHints(JSON.stringify({ suggestions: list }), board);
  const two = read([gate("a"), gate("b")]);
  expect(two[0].at).not.toEqual(two[1].at);
  expect(read([gate("a")], B.remove(b, "merge"))).toEqual([]);
  expect(read([{ id: "a", part: { kind: "k".repeat(41) } }])).toEqual([]);
  const odd = B.setNode(b, "spec", { w: 1.5 });
  expect(read([gate("a")], odd)[0].at).toEqual({ x: 2, y: 1 });
  expect(read([gate("a")], B.setNode(b, "spec", { x: 10000 }))).toMatchObject([{ at: { x: 9999, y: 1 } }]);
  const full = { ...b, links: [...b.links, ...Array.from({ length: 596 }, (_v, i) => ({ id: `x${i}`, from: "loop", to: "idea" }))] };
  expect(S.takeHint(full, two[0])).toBeNull();
});

test("pane: an answer holds while the agent still writes its file, and other words under the same id come back", async () => {
  const at = "/h/astrolabe/studio/boards/", path = `${at}b.suggest.json`, p = await pane({ [`${at}b.json`]: B.boardText(sample()), [path]: JSON.stringify(HINTS) });
  const text = p.d.files[path]!, tick = () => new Promise((done) => setTimeout(done, 0));
  p.d.files[path] = text.slice(0, 40);
  p.press("studio-keep"); await tick();
  p.d.files[path] = text; await p.view.readHints(p.cx);
  expect(p.view.hints.map((h: any) => h.id)).toEqual(["s2"]);
  p.d.files[path] = text.replace("Nothing stops it.", "Look again."); await p.view.readHints(p.cx);
  expect(p.view.hints.map((h: any) => h.id)).toEqual(expect.arrayContaining(["s2"]));
});

test("pane: a send that fails after the board was switched is still told", async () => {
  crew.agents = [claude()]; crew.sent = []; crew.out = { code: 1, stdout: "", stderr: "no such terminal" };
  const at = "/h/astrolabe/studio/boards/", p = await pane({ [`${at}b.json`]: B.boardText(sample()), [`${at}c.json`]: B.boardText(B.newBoard("c", "Other")) });
  let go = () => {}; crew.wait = new Promise((done) => { go = done; });
  p.press("studio-send"); await p.view.show("c", p.cx); go(); crew.wait = undefined; await new Promise((done) => setTimeout(done, 0));
  expect(p.view.trouble).toBe("Build loop was not sent: no such terminal.");
  crew.out = { code: 0, stdout: "", stderr: "" };
  const q = await pane(); q.view.beside = () => S.agentAt([claude()], "t9"); crew.agents = [claude({ reason: "permission" })]; crew.sent = [];
  q.press("studio-send"); await new Promise((done) => setTimeout(done, 0));
  expect(crew.sent).toEqual([]);
  crew.agents = [];
});

test("pane: new suggestions leave a view of the whole board alone, and a wire one can be pressed", async () => {
  const at = "/h/astrolabe/studio/boards/", p = await pane({ [`${at}b.json`]: B.boardText(sample()), [`${at}b.suggest.json`]: JSON.stringify(HINTS) });
  expect(p.view.view).toBeNull();
  p.drag([400, 146]);
  expect(p.view.sel).toBe("hint:s2");
});

test("pane: an answer reaches the suggestions file in the end, after half a file or a failed save", async () => {
  const at = "/h/astrolabe/studio/boards/", path = `${at}b.suggest.json`, files = () => ({ [`${at}b.json`]: B.boardText(sample()), [path]: JSON.stringify(HINTS) });
  const tick = () => new Promise((done) => setTimeout(done, 5)), left = (p: any) => JSON.parse(p.d.files[path]!).suggestions.filter((s: any) => s?.title).length;
  const p = await pane(files()), text = p.d.files[path]!;
  p.d.files[path] = text.slice(0, 40); p.press("studio-keep"); await tick();
  p.d.files[path] = text; await p.view.readHints(p.cx); await tick();
  expect(left(p)).toBe(0);
  const q = await pane(files());
  q.d.fail = "No space"; q.press("studio-keep"); await tick();
  expect(left(q)).toBe(1);
  q.d.fail = null; await q.view.open.save(); await tick();
  expect(left(q)).toBe(0);
  const r = await pane(files());
  r.d.fail = "No space"; r.press("studio-keep"); await tick();
  r.press("studio-note-saved"); await tick();
  expect([r.view.board.nodes.length, r.view.hints.map((h: any) => h.id)]).toEqual([4, ["s1", "s2"]]);
});

test("pane: a suggestion far away, or half a file, leaves the view alone", async () => {
  const at = "/h/astrolabe/studio/boards/", path = `${at}b.suggest.json`, p = await pane({ [`${at}b.json`]: B.boardText(sample()) }), was = p.view.now();
  p.d.files[path] = JSON.stringify({ suggestions: [{ id: "far", part: { kind: "gate", x: 9000, y: 9000 } }] }); await p.view.readHints(p.cx);
  expect(p.view.now()).toEqual(was);
  p.d.files[path] = JSON.stringify(HINTS); await p.view.readHints(p.cx);
  p.view.view = { x: -3000, y: -3000, s: 1 };
  for (const half of [JSON.stringify(HINTS).slice(0, 30), ""]) { p.d.files[path] = half; await p.view.readHints(p.cx); expect(p.view.hints).toHaveLength(2); }
  p.d.files[path] = JSON.stringify(HINTS); await p.view.readHints(p.cx);
  expect(p.view.view.x).toBe(-3000);
});

// ---- live ----

test("live: an agent is where its terminal's label says, and the one that waits comes first", () => {
  const b = sample(), on = (address: string, studio: string, more = {}) => claude({ address, labels: { studio }, ...more });
  const list = [on("a", "b/spec"), on("b", "b/spec", { status: "blocked", reason: "permission", title: "Toast" }), on("c", "other/spec"), on("d", "b/gone"), on("e", "b/spec/x"), claude({ address: "f" })];
  const crew = L.crewOf(list, list.map((a) => ({ address: a.address, labels: a.labels })), "b", b);
  expect([...crew].map(([id, here]: any) => [id, here.map((c: any) => [c.terminal, c.state])])).toEqual([["spec", [["b", "waiting"], ["a", "here"]]]]);
  expect(crew.get("spec")[0]).toMatchObject({ name: "Toast", why: "It's asking for permission." });
  expect(L.others(list, crew.get("spec"), "s1").map((o: any) => o.terminal)).toEqual(["c", "d", "e", "f"]);
});

test("live: the work goes on along a wire, or back, and lights the wires it went along", () => {
  const b = B.setLink(sample(), "l2", { verb: "hands-to" }), [on, back] = L.ways(b, "spec");
  expect([on, back]).toEqual([{ id: "merge", label: "merge", back: false }, { id: "idea", label: "idea", back: true }]);
  expect(L.ways({ ...b, links: [...b.links, { ...b.links.find((l: any) => l.id === "l2"), id: "twice" }] }, "spec")).toHaveLength(2);
  const next = L.moved(b, "spec", on), nodes = new Map(next.nodes.map((n: any) => [n.id, n]));
  expect(next.nodes.find((n: any) => n.id === "spec").state).toBe("done");
  expect(next.links.filter((l: any) => L.lit(l, nodes, new Map([["merge", [1]]]))).map((l: any) => l.id)).toEqual(["l2"]);
  expect(L.moved(next, "merge", { id: "spec", back: true }).nodes.find((n: any) => n.id === "spec").state).toBe("idle");
  expect(L.startText("/h/b.json", "b", "spec")).toContain("studio=b/<node id>");
});

test("live: with nothing picked, Claude starts on the first part, left to right, that has work and nobody on it", () => {
  const b = sample(), on = (sel: string | null, crew: string[] = [], board = b) => L.startsOn(board, sel, new Map(crew.map((id) => [id, [1]])))?.id ?? null;
  expect([on(null), on(null, ["idea"]), on(null, [], B.setNode(b, "idea", { state: "done" }))]).toEqual(["idea", "spec", "spec"]);
  expect(on(null, [], { ...b, nodes: [...b.nodes].reverse() })).toBe("idea"); // by place, not by the file's order
  // A picked part wins, unless someone is on it.
  expect([on("merge"), on("merge", ["merge"]), on("gone")]).toEqual(["merge", "idea", "idea"]);
  // A box, a note and what waits for you are only started on when picked.
  const quiet = { ...b, nodes: b.nodes.map((n: any) => (n.id === "loop" ? n : { ...n, kind: { idea: "note", spec: "gate", merge: "start" }[n.id as string] })) };
  expect([on(null, [], quiet), on("spec", [], quiet), on(null, ["idea", "spec", "merge"])]).toEqual([null, "spec", null]);
});

test("pane: live shows who is where, what waits, and moves them; nothing can be dragged or deleted", async () => {
  const tick = () => new Promise((done) => setTimeout(done, 0));
  crew.agents = [claude({ status: "blocked", reason: "question", space: "s1", labels: { studio: "b/spec" } }), claude({ address: "t8", title: "Other", labels: {} })]; crew.sent = []; crew.ran = [];
  const p = await pane();
  p.press("studio-mode-live");
  expect(p.draw()).toEqual(expect.arrayContaining(["Retry backoff", "It has a question for you.", "Answer it"]));
  p.press("studio-open"); expect(crew.ran).toEqual([["pane.focus", { terminal: "t9" }]]);
  p.drag([75, 218], [75, 530]); p.drag([75, 218]);
  expect([p.view.open.past.length, p.view.sel]).toEqual([0, "idea"]);
  p.key("delete"); p.key("cmd-z"); expect(p.view.board.nodes).toHaveLength(4);
  expect(p.draw()).toEqual(expect.arrayContaining(["Nobody here yet.", "Start Claude on “idea”"]));
  p.press("studio-bring-t8"); await tick();
  expect(crew.sent).toEqual([["label", "t8", "studio=b/idea"]]);
  crew.agents = [claude({ labels: { studio: "b/idea" } })]; crew.sent = [];
  p.press("studio-way-spec"); await tick();
  expect(crew.sent).toEqual([["label", "t9", "studio=b/spec"]]);
  expect([p.view.sel, (await p.file()).nodes.find((n: any) => n.id === "idea").state]).toEqual(["spec", "done"]);
  crew.agents = [];
});

test("pane: an agent started on a part is found by its new tab and put there; one that never shows is told", async () => {
  const tick = () => new Promise((done) => setTimeout(done, 5));
  crew.agents = []; crew.sent = []; crew.ran = [];
  const p = await pane();
  expect(p.draw().some((x: string) => x.startsWith("Start Claude"))).toBe(false);
  p.press("studio-mode-live");
  expect(p.draw()).toContain("Start Claude on “idea”"); // before any part is picked
  p.drag([225, 218]);
  crew.onRun = () => { crew.agents = [claude({ address: "new", space: "s1", tab_name: "spec", labels: {} })]; };
  p.press("studio-start"); await tick();
  expect(crew.ran[0][0]).toBe("tab.new");
  expect(crew.ran[0][1]).toMatchObject({ argv: ["claude"], name: "spec", focus: false });
  expect(crew.sent).toEqual([["label", "new", "studio=b/spec"]]);
  crew.onRun = undefined; crew.agents = [];
  p.press("studio-start"); await tick();
  expect([p.view.starting, p.view.said.error]).toEqual([null, true]);
  crew.agents = [];
});

test("pane: a suggestions file that can't be written is tried once, not forever; one kept, undone and suggested again waits again", async () => {
  const at = "/h/astrolabe/studio/boards/", path = `${at}b.suggest.json`, p = await pane({ [`${at}b.json`]: B.boardText(sample()), [path]: JSON.stringify(HINTS) });
  const tick = () => new Promise((done) => setTimeout(done, 5)), write = p.d.write;
  let tries = 0;
  p.d.write = async (file: string, text: string, was: string | null) => { if (file === path) { tries++; throw new Error("locked"); } return write(file, text, was); };
  p.press("studio-drop"); await tick();
  expect(p.view.trouble).toContain("can't be changed");
  const once = tries; for (let i = 0; i < 5; i++) { await p.view.readHints(p.cx); await tick(); }
  expect(tries).toBe(once);
  const two = JSON.stringify({ suggestions: HINTS.suggestions.slice(0, 2) }), q = await pane({ [`${at}b.json`]: B.boardText(sample()), [path]: two });
  q.press("studio-keep"); await tick(); q.press("studio-undo"); await tick();
  expect(q.view.hints.map((h: any) => h.id)).toEqual(["s2"]);
  q.d.files[path] = two; await q.view.readHints(q.cx); await tick();
  expect(q.view.hints.map((h: any) => h.id)).toEqual(["s1", "s2"]);
});

test("pane: Live offers only agents on this computer, and a late start says so on the board it was for", async () => {
  const tick = () => new Promise((done) => setTimeout(done, 5));
  crew.agents = [claude({ address: "far1", title: "Faraway", space: "far", labels: {} })]; crew.sent = []; crew.ran = [];
  const p = await pane();
  p.press("studio-mode-live"); p.drag([225, 218]);
  expect(p.draw()).not.toContain("Faraway");
  // One in a tab of the same name that has its own place is another pane's.
  crew.onRun = () => { crew.agents = [claude({ address: "theirs", space: "s1", tab_name: "spec", labels: { studio: "b/merge" } })]; };
  p.press("studio-start"); p.view.start("idea", p.cx);
  expect([crew.ran.length <= 1, p.view.said.text]).toEqual([true, "Claude is still starting on spec. Try again in a moment."]);
  await tick();
  expect(crew.sent).toEqual([]);
  expect(p.view.said.text).toContain("Claude isn't up yet on spec");
  crew.onRun = undefined; crew.agents = []; crew.ran = [];
  p.view.open.disk = null; p.press("studio-start"); await tick();
  expect([crew.ran, p.view.said.text]).toEqual([[], "Not started: the diagram isn't saved yet."]);
  const was = p.view.open; p.view.open = { ...was, file: "other", board: was.board }; p.view.tell(was, "late");
  expect(p.view.trouble).toContain(": late");
  crew.agents = [];
});

test("pane: Live's head names the part Claude starts on, picks it, and is busy only on that board", async () => {
  const tick = () => new Promise((done) => setTimeout(done, 5));
  crew.agents = [claude({ address: "t8", title: "Other", labels: { studio: "b/idea" } })]; crew.sent = []; crew.ran = [];
  const p = await pane();
  expect(p.draw()).toContain("Undo");
  p.press("studio-mode-live");
  expect(p.draw()).toContain("Start Claude on “spec”"); // someone is on idea already
  crew.agents = [claude({ address: "t8", title: "Other", labels: {} })];
  expect(p.draw()).not.toContain("Undo");
  p.view.size = { width: 420, height: 700 };
  expect(p.draw()).toContain("Start on “idea”"); // short, but still says where
  p.view.size = { width: 900, height: 700 };
  p.press("studio-start");
  expect(p.view.sel).toBe("idea"); // nothing was picked before the press
  const said = p.draw();
  expect(said).toEqual(expect.arrayContaining(["Starting on “idea”…", "Claude is starting here."]));
  expect(said).not.toContain("Bring one over");
  p.press("studio-start");
  await tick();
  expect(crew.ran).toHaveLength(1);
  // Another board isn't busy, and a press there says what is.
  p.view.starting = { file: "other", id: "x", name: "Elsewhere" };
  expect(p.draw()).toContain("Start Claude on “idea”");
  p.press("studio-start");
  expect([crew.ran.length, p.view.said.text]).toEqual([1, "Claude is still starting on Elsewhere. Try again in a moment."]);
  crew.agents = [];
});

test("pane: a suggestion doesn't move the view while Live, which doesn't show it", async () => {
  const at = "/h/astrolabe/studio/boards/", p = await pane({ [`${at}b.json`]: B.boardText(sample()) });
  p.press("studio-mode-live"); p.view.view = { x: -3000, y: -3000, s: 1 };
  p.d.files[`${at}b.suggest.json`] = JSON.stringify(HINTS); await p.view.readHints(p.cx);
  expect(p.view.view.x).toBe(-3000);
});

// ---- what Cadence Studio's page does too: quarter cells, how wires are drawn, several parts at once, copy and paste ----

const spot = (n: any) => [n.x, n.y, n.dx ?? 0, n.dy ?? 0];
const nodeOf = (b: any, id: string) => b.nodes.find((n: any) => n.id === id);

test("board: a part moves by quarter cells, whole ones keep its shift, and a box stays on whole cells", () => {
  const b = sample(), off = B.moveAll(b, ["merge"], 1, -1);
  expect(spot(nodeOf(off, "merge"))).toEqual([3, 1, 1, -1]);
  expect(spot(nodeOf(B.move(off, "merge", 1, 0), "merge"))).toEqual([4, 1, 1, -1]);
  expect(spot(nodeOf(B.moveAll(off, ["merge"], 2, 0), "merge"))).toEqual([4, 1, -1, -1]); // the nearer cell has it
  expect(nodeOf(B.moveAll(off, ["merge"], -1, 1), "merge")).toMatchObject({ dx: 0, dy: 0 });
  expect(B.boardText(b)).not.toContain('"dx"');
  expect(B.moveAll(b, ["loop"], 1, 1)).toBe(b);
  expect(spot(nodeOf(B.moveAll(b, ["loop", "merge"], 5, 0), "merge"))).toEqual([4, 1, 0, 0]);
  expect(B.nudge({ x: 0, y: 0, dx: 9, dy: "2" })).toEqual({ x: 0, y: 0 });
  // Two that move together may take each other's place, not a third one's.
  expect(spot(nodeOf(B.moveAll(b, ["idea", "spec"], 4, 0), "spec"))).toEqual([2, 1, 0, 0]);
  expect(B.moveAll(b, ["idea", "spec"], 8, 0)).toBe(b);
});

test("board: lining parts up puts none on another, and equal gaps keep both ends", () => {
  const node = (id: string, x: number, y: number) => ({ id, kind: "step", label: id, state: "idle", x, y });
  const b = { ...B.newBoard("b", "B"), nodes: [node("a", 0, 0), node("b", 0, 3), node("c", 7, 1)] };
  const row = B.arrange(b, ["a", "b", "c"], "row");
  expect(row.nodes.map(spot)).toEqual([[0, 0, 0, 0], [1, 0, 0, 0], [7, 0, 0, 0]]);
  expect(B.arrange(row, ["a", "b", "c"], "across").nodes.map((n: any) => n.x * 4 + (n.dx ?? 0))).toEqual([0, 14, 28]);
  expect(B.arrange(b, ["a", "b"], "across")).toBe(b);
  expect(B.arrange(b, ["a"], "row")).toBe(b);
});

test("board: another kind keeps a typed name and the wires; a name nobody typed goes along", () => {
  const b = B.addPart(sample(), part("step"), { x: 5, y: 5 }, null, seeded());
  expect(nodeOf(B.setKind(b.board, b.id, part("end")), b.id)).toMatchObject({ kind: "end", label: part("end").label });
  const kept = B.setKind(sample(), "idea", part("end"));
  expect(nodeOf(kept, "idea")).toMatchObject({ kind: "end", label: "idea" });
  expect(kept.links).toEqual(sample().links);
});

test("board: copied parts come back as new ones with their wires; text from elsewhere is checked", () => {
  const b = sample(), raw = B.copyParts(b, ["loop"]).text, clip = JSON.parse(raw);
  expect([clip.format, clip.nodes.map((n: any) => n.id), clip.links.length]).toEqual(["cadence-studio-parts", ["loop", "idea", "spec"], 2]);
  const made = B.pasteParts(b, raw, null, seeded());
  expect(made.ids).toHaveLength(3);
  expect(new Set(made.board.nodes.map((n: any) => n.id)).size).toBe(7);
  expect(made.board.links).toHaveLength(5);
  expect(spot(nodeOf(made.board, made.ids[0]))).toEqual([0, 2, 0, 0]);
  expect(B.boardProblem?.(made.board) ?? null).toBeNull();
  expect(B.pasteParts(b, B.copyParts(b, ["idea"]).text, { x: 3, y: 1 }, seeded()).board.nodes.at(-1)).not.toMatchObject({ x: 3, y: 1 });
  for (const junk of ["", "hello", "{}", '{"format":"cadence-studio-parts"}', '{"format":"cadence-studio-parts","nodes":[{"id":"a","data":{"kind":"../x","label":"a","x":0,"y":0}}]}']) expect(B.pasteParts(b, junk).error).toBeString();
  const odd = B.pasteParts(b, JSON.stringify({ format: "cadence-studio-parts", nodes: [{ id: "a", data: { kind: "step", label: "A", state: "nope", x: 9, y: 9, run: "rm" } }], links: [{ data: { from: "a", to: "merge" } }] }), null, seeded());
  expect(odd.board.nodes.at(-1)).not.toHaveProperty("run");
  expect([odd.board.nodes.at(-1).state, odd.board.links.length]).toEqual(["idle", 3]);
});

test("plan: wires on one side of a part each end on their own point, and none cross on the way in", () => {
  const node = (id: string, x: number, y: number) => ({ id, kind: "step", label: id, state: "idle", x, y });
  const b = { ...B.newBoard("b", "B"), nodes: [node("a", 0, 0), node("b", 0, 1), node("c", 0, 2), node("to", 2, 1)], links: ["c", "a", "b"].map((from, i) => ({ id: `w${i}`, from, to: "to" })) };
  const end = (from: string) => P.wires(b).find((w: any) => w.link.from === from).steps.at(-1).slice(-2);
  expect([end("a")[1] < end("b")[1], end("b")[1] < end("c")[1]]).toEqual([true, true]);
  for (const id of ["a", "b", "c"]) expect(Math.hypot(end(id)[0] - 375, end(id)[1] - 218)).toBeCloseTo(36, 3); // on the part's edge
});

test("plan: a bent, straight or square wire goes where it is told, and its middle can be pulled", () => {
  const set = (change: any) => P.wires(B.setLink(sample(), "l2", change)).find((w: any) => w.link.id === "l2");
  expect(set({ bend: 4 }).mid[1] - set({}).mid[1]).toBe(4 * P.STEP.y);
  expect(set({ route: "straight", bend: 2 }).steps.map((s: any) => s[0])).toEqual(["M", "L", "L"]);
  expect(set({ route: "elbow", bend: 1 }).axis).toBe("x");
  expect(set({ route: "zigzag", bend: 99, ends: 7, line: "wavy" }).look).toEqual({ route: "curved", bend: 0, ends: "end", line: null });
  const w = set({ bend: 4 });
  expect([P.bendBy(w, 0, 3 * P.STEP.y, 8), P.bendBy(w, 0, 900, 8)]).toEqual([7, 8]);
  const b = B.setLink(sample(), "l2", { bend: 4 });
  expect(P.hit(b, ...w.mid, { picked: "l2" })).toMatchObject({ type: "bend", id: "l2" });
  expect(P.hit(b, ...w.steps.at(-1).slice(-2), { picked: "l2" })).toMatchObject({ type: "end", end: "to" });
});

test("pane: a part lands on a quarter cell, and a rough drop on the whole one", async () => {
  const p = await pane();
  p.drag([525, 218], [525 + 76, 218 + 5]);
  expect(nodeOf(await p.file(), "merge")).toMatchObject({ x: 4, y: 1, dx: -2 });
  p.key("shift-down"); p.key("shift-right");
  expect(nodeOf(await p.file(), "merge")).toMatchObject({ x: 4, y: 1, dx: -1, dy: 1 });
});

test("pane: Shift picks more, and what is picked moves, lines up, changes and goes as one step", async () => {
  const p = await pane();
  p.drag([225, 218]); p.drag([525, 218], null, 1, true);
  expect(p.view.picks().sort()).toEqual(["merge", "spec"]);
  expect(p.draw()).toContain("2 parts picked");
  p.drag([525, 218], [525, 218 + 2 * 156]);
  expect((await p.file()).nodes.filter((n: any) => n.y === 3).map((n: any) => n.id)).toEqual(["merge", "spec"]);
  p.press("studio-line-column"); p.press("studio-state-done");
  expect((await p.file()).nodes.filter((n: any) => n.state === "done").map((n: any) => n.x)).toEqual([1, 1]);
  p.key("delete");
  expect((await p.file()).nodes.map((n: any) => n.id)).toEqual(["idea", "loop"]);
  p.key("cmd-z");
  expect((await p.file()).nodes).toHaveLength(4);
  p.key("escape"); p.drag([440, 130], [620, 700], 1, true);
  p.key("cmd-a"); expect(p.view.picks()).toHaveLength(4);
  p.drag([75, 218]); expect(p.view.picks()).toEqual(["idea"]);
});

test("pane: a frame pulled with Shift picks what it touches; the board itself stays put", async () => {
  const p = await pane(), was = p.view.now();
  p.drag([170, 330], [600, 140], 1, true);
  expect(p.view.picks().sort()).toEqual(["merge", "spec"]);
  expect(p.view.now()).toEqual(was);
});

test("pane: copy, cut, paste and duplicate; a clipboard with something else says so", async () => {
  const p = await pane();
  p.drag([225, 218]); p.key("cmd-c"); p.key("cmd-v");
  expect((await p.file()).nodes).toHaveLength(5);
  expect(p.view.sel).not.toBe("spec");
  p.key("cmd-d"); expect((await p.file()).nodes).toHaveLength(6);
  p.key("cmd-x"); expect((await p.file()).nodes).toHaveLength(5);
  p.view.over({ local_position: { x: 525 * p.view.now().s + p.view.now().x, y: 530 * p.view.now().s + p.view.now().y } }, p.cx);
  p.key("cmd-v");
  expect((await p.file()).nodes.some((n: any) => n.x === 3 && n.y === 3)).toBe(true);
  p.cx.clip = "a line of text"; p.key("cmd-v");
  expect(p.view.note().text).toContain("no diagram parts");
});

test("pane: Change gives a part another picture and keeps its place, name and wires", async () => {
  const p = await pane();
  p.drag([75, 218]); p.press("studio-change");
  expect(p.view.menu.change).toBe("idea");
  p.press("studio-kind-end");
  expect(nodeOf(await p.file(), "idea")).toMatchObject({ kind: "end", label: "idea", x: 0, y: 1 });
  expect((await p.file()).links).toHaveLength(3);
  expect(p.view.sel).toBe("idea");
});

test("pane: a wire's card sets its line, arrows, shape and words, and the usual way isn't written down", async () => {
  const p = await pane(), l2 = async () => (await p.file()).links.find((l: any) => l.id === "l2");
  p.drag([400, 218]);
  p.press("studio-line-dashed"); p.press("studio-ends-both"); p.press("studio-route-elbow");
  expect(await l2()).toMatchObject({ line: "dashed", ends: "both", route: "elbow" });
  p.press("studio-line-dotted"); p.press("studio-ends-end"); p.press("studio-route-curved"); // blocks is dotted by itself
  expect(Object.keys(await l2()).sort()).toEqual(["from", "id", "label", "to", "verb"]);
  p.view.name.input.set_value(""); p.view.commitName();
  expect(await l2()).not.toHaveProperty("label");
  p.view.name.input.set_value("later"); p.view.commitName();
  expect((await l2()).label).toBe("later");
});

test("pane: a picked wire bends by its middle and moves by its ends", async () => {
  const p = await pane(), way = () => P.wires(p.view.board).find((w: any) => w.link.id === "l2"), l2 = async () => (await p.file()).links.find((l: any) => l.id === "l2");
  p.drag([340, 218]);
  expect(p.view.sel).toBe("l2");
  const [x, y] = way().mid;
  p.drag([x, y], [x, y + 3 * P.STEP.y]);
  expect((await l2()).bend).toBe(3);
  p.press("studio-unbend"); expect(await l2()).not.toHaveProperty("bend");
  p.drag(way().steps[0].slice(-2), [75, 218]);
  expect(await l2()).toMatchObject({ from: "idea", to: "merge" });
  p.drag(way().steps.at(-1).slice(-2), [525, 560]); // onto nothing: it stays
  expect(await l2()).toMatchObject({ from: "idea", to: "merge" });
  p.view.pick("l1"); p.drag(P.wires(p.view.board).find((w: any) => w.link.id === "l1").steps.at(-1).slice(-2), [525, 218]); // there is one like it
  expect((await p.file()).links.find((l: any) => l.id === "l1").to).toBe("spec");
});

test("pane: cutting a box takes what is in it, so pasting it back makes no second copy", async () => {
  const p = await pane();
  p.view.pick("loop"); p.key("cmd-x");
  expect((await p.file()).nodes.map((n: any) => n.id)).toEqual(["merge"]);
  p.key("cmd-v");
  expect((await p.file()).nodes.map((n: any) => n.label).sort()).toEqual(["idea", "loop", "merge", "spec"]);
  p.key("cmd-z"); p.key("cmd-z");
  expect((await p.file()).nodes).toHaveLength(4);
});

test("pane: Shift and an arrow move a box by a whole cell, and what is picked with it", async () => {
  const p = await pane();
  p.view.pickAll(["loop", "merge"]); p.key("shift-down");
  expect((await p.file()).nodes.map((n: any) => n.y)).toEqual([2, 1, 2, 2]);
});

test("board: a copy that paste would not take back whole is refused", () => {
  const b = sample(), odd = B.setNode(b, "idea", { note: "x".repeat(2001) });
  expect(B.copyParts(odd, ["idea"])).toMatchObject({ error: expect.stringContaining("can't be copied") });
  const { state: _s, ...bare } = nodeOf(b, "idea");
  expect(B.pasteParts(b, B.copyParts({ ...b, nodes: [bare] }, ["idea"]).text).ids).toHaveLength(1);
});

test("pane: a box that would cut across another says so, and Make box takes the room there is", async () => {
  const node = (id: string, x: number, y: number, more = {}) => ({ id, kind: "step", label: id, state: "idle", x, y, ...more });
  const b = { ...B.newBoard("b", "Two"), nodes: [node("out", 0, 0, { w: 3, h: 2 }), node("a", 1, 1), node("two", 3, 0, { w: 2, h: 2 })] };
  expect(core.moveAll(b, ["two"], -4, 0)).toEqual({ error: "partial-overlap" });
  expect(B.refusal({ error: "partial-overlap" })).toContain("cut across");
  const p = await pane({ "/h/astrolabe/studio/boards/b.json": B.boardText(b) });
  // The arrows go past a box's edge; a drop that would cut across it says so until the next edit.
  p.view.pick("two"); p.key("left");
  expect([p.view.node("two").x, p.view.said]).toEqual([1, null]); // into the larger box, past its edge
  p.key("right");
  expect([p.view.node("two").x, p.view.said]).toEqual([3, null]); // and out again
  p.view.place(core.moveAll(p.view.board, ["two"], -4, 0), p.cx, true);
  expect(p.view.note().text).toContain("cut across");
  p.key("right");
  expect([p.view.node("two").x, p.view.said]).toEqual([4, null]);
  expect(B.refusal({ error: "occupied-cell" }, true)).toContain("exactly that place");
  expect(B.boxed(b, "a").board.nodes[1]).toMatchObject({ w: 2, h: 1 });
  // Two boxes of one size side by side, the widest too: past the place where they would be the same.
  for (const w of [3, 12]) {
    const pair = await pane({ "/h/astrolabe/studio/boards/b.json": B.boardText({ ...b, nodes: [node("one", 0, 0, { w, h: 2 }), node("two", w, 0, { w, h: 2 })] }) });
    pair.view.pick("two"); pair.key("left");
    expect(pair.view.node("two").x).toBe(-w);
  }
  // Two boxes on the same cells already don't stop what holds them.
  const twins = { ...b, nodes: [node("out", 0, 0, { w: 4, h: 4 }), node("one", 1, 1, { w: 2, h: 2 }), node("same", 1, 1, { w: 2, h: 2 })] };
  expect(B.moveAll(twins, ["out"], 4, 0).nodes.map((n: any) => n.x)).toEqual([1, 2, 2]);
  // Wired parts that share a cell are joined straight down, not over the top.
  const shared = { ...b, nodes: [node("up", 0, 0, { dy: -2 }), node("low", 0, 0, { dy: 1 })], links: [{ id: "l", from: "up", to: "low" }] };
  expect(P.wires(shared)[0].steps).toHaveLength(2);
});
