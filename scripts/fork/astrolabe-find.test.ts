// FORK(find): the shared Find bar (find.js): what it finds, where it goes, and when a key is dropped.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";

const mods = new URL("../../defaults/mods/", import.meta.url);
const canonical = await readFile(new URL("../shared/find.js", mods), "utf8");

function world(on: any = {}) {
  let now = 5_000;
  const spawned: any[] = [], fired: any = {}, timers: any[] = [], log: string[] = [];
  const el = (): any => { const self: any = new Proxy(() => {}, { get: (_t, k) => (k === "when" ? (yes: boolean, f: any) => { if (yes) f(self); return self; } : k === "child" ? (x: any) => { if (typeof x === "string") log.push(x); return self; } : () => self) }); return self; };
  const box: any = { text: "", on: (k: string, f: any) => { fired[k] = f; }, value: () => box.text, focus: () => log.push("focus"), blur: () => log.push("blur"), set_selected_range() {} };
  const body = canonical.replace(/^import .*;\n/gm, "").replace(/^export /gm, "");
  const lib = new Function("svg", "div", "h_flex", "Input", "InputState", "RADIUS", "STATE", "TEXT", "liftText", "sink", "Date", `${body}; return { Find, WIDE };`)(el, el, el, { new: el }, { new: () => box }, {}, {}, {}, () => {}, {}, { now: () => now });
  const cx: any = { notify() {}, stop_propagation() {}, spawn: (f: any) => { spawned.push(f(cx)); }, sleep: async () => {}, timer: { after: (_ms: number, f: any) => timers.push(f) } };
  const find = new lib.Find({ can: () => true, ...on });
  return { ...lib, find, cx, log, el, rest: () => Promise.all(spawned.splice(0)), run: () => timers.splice(0).forEach((f) => f()), open: (late = 0) => find.hear(`find:${now - late}`, cx), type: (s: string) => { box.text = s; fired.change(null, cx); }, enter: (shift = false) => fired.submit({ shift }, cx) };
}

// What the app answers a TextView with.
function placesIn(text: string, words: string) {
  const places: number[] = [];
  for (let i = words ? text.indexOf(words) : -1; i >= 0; i = text.indexOf(words, i + words.length)) places.push(i, i + words.length);
  return { places, more: false };
}

// A TextView that records what it was told and answers as the app does.
function view(w: any, text: string) {
  const said: any = { marks: [], jumps: [] };
  const v: any = { on_scroll_change: (f: any) => { said.scroll = f; return v; }, find_words: (s: string) => { said.words = s; return v; }, on_find: (f: any) => { said.tell = f; return v; },
    highlight_range: (a: number, b: number, c: string) => { said.marks.push([a, b, c]); return v; }, scroll_to_offset: (o: number, _a: string, r: number) => { said.jumps.push([o, r]); return v; } };
  const draw = (key = "a.md") => { said.marks = []; said.jumps = []; w.find.mark(v, { accent: "#aa0000" }, key); return said; };
  return { draw, answer: () => said.tell({ words: said.words, ...placesIn(text, said.words) }, w.cx) };
}

test("find: shared find.js has no per-mod duplicates, and every mod importing it reads the key", async () => {
  let users = 0;
  for (const m of await readdir(mods)) {
    const copy = await readFile(new URL(`${m}/find.js`, mods), "utf8").catch(() => null);
    expect(copy, `${m}/find.js`).toBeNull();
    if (m === "astrolabe-kit") continue; // hands it on (astrolabe-kit.test.ts)
    const all = await Promise.all((await readdir(new URL(`${m}/`, mods))).filter((f) => f.endsWith(".js")).map((f) => readFile(new URL(`${m}/${f}`, mods), "utf8")));
    if (!all.some((s) => /from "astrolabe\/find(?:\.js)?"/.test(s))) continue;
    users++;
    for (const call of [/find\.hear\(/, /find\.area\(/]) expect(all.some((s) => call.test(s)), `${m} never calls ${call}`).toBe(true);
  }
  expect(users).toBeGreaterThan(1);
});

test("find: typing goes to the first place from where the text is scrolled, Return on from there and round", () => {
  const w = world(), text = "cat dog cat dog cat", v = view(w, text);
  v.draw().scroll({ offset: 5 });
  w.open(); w.type("cat");
  expect(v.draw().jumps).toEqual([]); // not answered yet
  v.answer();
  const at = v.draw();
  expect(at.jumps).toEqual([[8, 1]]);
  expect(at.marks.map((m: any) => m[2])).toEqual(["#aa000038", "#aa00008c", "#aa000038"]);
  expect(w.find.says()).toBe("2 / 3");
  w.enter(); expect(v.draw().jumps).toEqual([[16, 2]]);
  w.enter(); expect(v.draw().jumps).toEqual([[0, 3]]);
  w.enter(true); expect(v.draw().jumps).toEqual([[16, 4]]);
  w.run(); expect(v.draw().jumps).toEqual([]); // asked for once
  // The same words told again (the text changed): the count follows, the view stays.
  v.answer(); expect(v.draw().jumps).toEqual([]);
  expect(w.find.says()).toBe("3 / 3");
  w.type("cow"); v.draw(); v.answer(); expect(w.find.says()).toBe("No matches");
  w.enter(); expect(v.draw().jumps).toEqual([]);
  w.type(""); expect([w.find.says(), v.draw().marks]).toEqual(["", []]);
});

test("find: an answer about words that were typed over is dropped, and another file is not scrolled", () => {
  const w = world(), v = view(w, "ab a");
  w.open(); w.type("a"); v.draw(); const { tell } = v.draw();
  w.type("ab"); tell({ words: "a", places: [0, 1, 3, 4], more: false }, w.cx);
  expect(w.find.says()).toBe("");
  v.draw(); v.answer(); expect(w.find.says()).toBe("1 / 1");
  expect(v.draw("b.md").jumps).toEqual([]);
});

test("find: closed, it marks nothing and gives the keyboard back; opened again it keeps the words", () => {
  const w = world({ back: () => w.log.push("back") }), v = view(w, "a a");
  w.open(); w.run(); expect(w.log).toContain("focus");
  w.type("a"); v.draw(); v.answer();
  w.find.close(w.cx);
  expect(w.log.at(-1)).toBe("back");
  expect(v.draw().marks).toEqual([]);
  w.open(); expect(v.draw().marks.length).toBe(2); expect(w.find.says()).toBe("1 / 2");
});

test("find: an editor looks and marks by itself, and a new one is asked once it is drawn", async () => {
  const editor = (name: string, many: number) => ({ focus: () => w.log.push(`${name} focus`), find: (words: string, by = 0) => { w.log.push(`${name} ${words} ${by}`); return words ? [2, many] : [0, 0]; } });
  const w = world({ code: () => now }), one = editor("one", 3), two = editor("two", 5);
  let now: any = one;
  const cx = { ...w.cx, spawned: [] as any[], sleep: async () => {}, spawn(f: any) { cx.spawned.push(f(cx)); } };
  w.open(); w.type("a"); w.enter(); w.enter(true);
  expect(w.log).toEqual(["one a 0", "one a 1", "one a -1"]);
  expect(w.find.says()).toBe("2 / 3");
  w.find.area(w.el(), {}, cx); expect(cx.spawned.length).toBe(0);
  now = two; w.find.area(w.el(), {}, cx); await Promise.all(cx.spawned);
  expect(w.log).toContain("two a 0"); expect(w.find.says()).toBe("2 / 5");
  w.find.close(w.cx);
  expect(w.log.slice(-2)).toEqual(["two  0", "two focus"]);
});

test("find: opened again on another file, it waits for that file's own places", () => {
  const w = world(), a = view(w, "...... cat"), b = view(w, "cat");
  w.open(); w.type("cat"); a.draw("a.md"); a.answer(); w.find.close(w.cx);
  b.draw("b.md"); w.open();
  expect([b.draw("b.md").jumps, w.find.says()]).toEqual([[], ""]);
  b.answer(); b.draw("b.md"); b.answer(); // none, then the words
  expect([b.draw("b.md").jumps.map((j: any) => j[0]), w.find.says()]).toEqual([[0], "1 / 1"]);
});

test("find: another file with the very same text is counted again, though the view tells each answer once", () => {
  const w = world(), v = view(w, "cat"); let told = "";
  const draw = (key: string) => { const said = v.draw(key); if (said.words !== told) { told = said.words; v.answer(); return true; } return false; };
  w.open(); w.type("cat"); while (draw("a.md")); expect(w.find.says()).toBe("1 / 1");
  while (draw("b.md")); expect(w.find.says()).toBe("1 / 1");
});

test("find: an editor left for the drawn text loses its marks, and is asked again when it is back", async () => {
  const log: string[] = [], one = { focus() {}, find: (words: string) => { log.push(words); return words ? [1, 1] : [0, 0]; } };
  let now: any = one;
  const w = world({ code: () => now }), v = view(w, "a dog");
  const cx = { ...w.cx, spawned: [] as any[], sleep: async () => {}, spawn(f: any) { cx.spawned.push(f(cx)); } };
  const draw = async () => { w.find.area(w.el(), {}, cx); await Promise.all(cx.spawned); };
  w.open(); w.type("cat"); await draw();
  w.find.changed(); expect(w.find.says()).toBe("");
  now = null; await draw(); expect(log).toEqual(["cat", ""]);
  w.type("dog"); v.draw(); v.answer(); expect(w.find.says()).toBe("1 / 1");
  now = one; await draw(); expect(log.at(-1)).toBe("dog");
});

test("find: a key read late, or with nothing to look in, opens nothing", () => {
  const late = world(); expect(late.open(5_000)).toBe(true); expect(late.find.shown).toBe(false);
  const none = world({ can: () => false }); none.open(); expect(none.find.shown).toBe(false);
  expect(none.find.hear("row-down:1", none.cx)).toBe(false);
});

test("find: in a pane's own lines it answers at once, marks parts of a line, and starts at the line on screen", async () => {
  let now = { of: "a", lines: ["Cat cat", "", "a\tCAT.", "İ cat"] }; const went: number[][] = [];
  const w = world({ lines: () => now, top: () => 2 * w.WIDE, go: (at: number) => went.push([Math.floor(at / w.WIDE), at % w.WIDE]) });
  const t = { accent: "#aa0000" };
  w.open(); w.find.area(w.el(), t, w.cx); await w.rest(); // drawn once before anything is typed
  w.type("cat");
  expect([went, w.find.says(), w.find.parts]).toEqual([[[2, 2]], "3 / 4", 5]);
  expect(w.find.pieces(0, t)).toEqual([["Cat", "#aa000038"], [" ", null], ["cat", "#aa000038"]]);
  expect(w.find.pieces(1, t)).toBe(null);
  expect(w.find.pieces(2, t)).toEqual([["a\t", null], ["CAT", "#aa00008c"], [".", null]]);
  w.enter(); w.enter(); expect(went.slice(1)).toEqual([[3, 2], [0, 0]]);
  w.type("a cat"); expect(w.find.pieces(2, t)).toEqual([["a\tCAT", "#aa00008c"], [".", null]]);
  // Another file: counted in the draw, and not gone to.
  now = { of: "b", lines: ["a cat"] }; went.length = 0;
  w.find.area(w.el(), t, w.cx); expect([w.find.says(), w.find.pieces(0, t)]).toEqual(["", null]);
  await w.rest(); expect([went, w.find.says()]).toEqual([[], "1 / 1"]);
  now = { of: "b", lines: Array(3000).fill("a cat" + " ".repeat(95)) }; w.find.area(w.el(), t, w.cx); w.type("a CAT"); // typed while the lines are readied
  expect(w.find.says()).toBe(""); await w.rest();
  expect(w.find.says()).toBe("1 / 1000+"); expect(w.find.pieces(2000, t)).toBe(null);
  // Swapped again before the first ones were readied.
  w.type("cat"); now = { of: "c", lines: ["cat"] }; w.find.area(w.el(), t, w.cx); now = { of: "d", lines: ["dog", "cat cat"] }; w.find.area(w.el(), t, w.cx);
  await w.rest(); expect(w.find.says()).toBe("1 / 2");
  w.type("cow"); expect([w.find.says(), w.find.pieces(0, t)]).toEqual(["No matches", null]);
});
