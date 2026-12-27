// FORK(filter): the shared filter box (filter.js), and what the Files tree's looks through (files/everyfile.js).
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";

const mods = new URL("../../defaults/mods/", import.meta.url);
const canonical = await readFile(new URL("files/filter.js", mods), "utf8");
const bare = (text: string) => text.replace(/^import .*;\n/gm, "").replace(/^export /gm, "");
const { parseFiles, search, SHOWN } = new Function("exec", "READ", `${bare(await readFile(new URL("files/everyfile.js", mods), "utf8"))}; return { parseFiles, search, SHOWN };`)(null, []);

function world(on: any = {}) {
  let now = 5_000;
  const fired: any = {}, timers: any[] = [], log: string[] = [];
  const box: any = { text: "", on: (k: string, f: any) => { fired[k] = f; }, value: () => box.text, set_value: (s: string) => { box.text = s; }, focus: () => log.push("focus"), set_selected_range: (r: any) => log.push(`${r.start}-${r.end}`) };
  const Filter = new Function("div", "h_flex", "Input", "InputState", "RADIUS", "TEXT", "liftText", "sink", "Date", `${bare(canonical)}; return Filter;`)(null, null, null, { new: () => box }, {}, {}, null, null, { now: () => now });
  const list: any = { at: null, shown: false, heard: [], hear: (text: string) => list.heard.push(text) };
  const cx: any = { notify() {}, timer: { after: (_ms: number, f: any) => timers.push(f) } };
  const filter = new Filter({ list, can: () => true, back: () => log.push("back"), ...on });
  const letter = (c: string, late = 0) => filter.hear(`filter-${c.codePointAt(0)!.toString(16)}:${now - late}`, cx);
  return { filter, list, cx, log, box, letter, find: () => filter.hear(`find:${now}`, cx), type: (s: string) => { box.text = s; fired.change(null, cx); }, enter: () => fired.submit({}, cx), run: () => timers.splice(0).forEach((f) => f()) };
}

test("filter: every copy is the same bytes, and its mod uses all of it", async () => {
  let copies = 0;
  for (const m of await readdir(mods)) {
    const copy = await readFile(new URL(`${m}/filter.js`, mods), "utf8").catch(() => null);
    if (copy === null) continue;
    expect(copy, `${m}/filter.js`).toBe(canonical);
    copies++;
    const all = await Promise.all((await readdir(new URL(`${m}/`, mods))).filter((f) => f.endsWith(".js") && f !== "filter.js").map((f) => readFile(new URL(`${m}/${f}`, mods), "utf8")));
    for (const call of ["hear", "keep", "settle", "bar", "area", "none"]) expect(all.some((s) => new RegExp(`filter\\.${call}\\(`).test(s)), `${m} never calls filter.${call}`).toBe(true);
  }
  expect(copies).toBe(3);
});

test("filter: letters typed before the box has the keyboard are all kept", () => {
  const w = world();
  expect(w.letter("R")).toBe(true); w.letter("é");
  expect([w.filter.shown, w.filter.words, w.box.text]).toEqual([true, "ré", "Ré"]);
  w.run();
  expect(w.log).toEqual(["focus", "2-2", "focus", "2-2"]);
  expect(w.filter.has("aRÉb")).toBe(true);
  expect(w.filter.hear("row-down:5000", w.cx)).toBe(false);
});

test("filter: a late letter, and one with no list on screen, do nothing", () => {
  const w = world(); w.letter("r", 500); expect(w.filter.shown).toBe(false);
  const off = world({ can: () => false }); off.letter("r"); expect(off.filter.shown).toBe(false);
});

test("filter: ⌘F opens it empty, or is left to Find", () => {
  const w = world(); expect(w.find()).toBe(true); expect([w.filter.shown, w.filter.words]).toEqual([true, ""]);
  w.type("re"); w.find(); w.log.length = 0; w.run(); expect(w.log.at(-1)).toBe("0-2"); // picked, to type others
  const other = world({ finds: () => false }); expect(other.find()).toBe(false); expect(other.filter.shown).toBe(false);
});

test("filter: new words pick the first row; the same words keep the row picked while it is there", () => {
  const w = world();
  w.filter.settle(["a"]); expect(w.list.at).toBe(null); // no words, nothing picked
  w.letter("r"); w.filter.settle(["a", "b"]); expect([w.list.at, w.list.shown]).toEqual(["a", true]);
  w.list.at = "b"; w.filter.settle(["a", "b"]); expect(w.list.at).toBe("b");
  w.filter.settle(["a"]); expect(w.list.at).toBe("a");
  w.type("x"); w.filter.settle([]); expect(w.list.at).toBe(null);
  w.enter(); expect(w.list.heard).toEqual(["row-open:5000"]);
});

test("filter: Escape and another folder turn it off, and it starts empty again", () => {
  const w = world();
  w.filter.keep("one"); w.letter("r"); w.filter.keep("one"); expect(w.filter.shown).toBe(true);
  w.filter.close(w.cx); expect([w.filter.shown, w.filter.words, w.log.at(-1)]).toEqual([false, "", "back"]);
  w.letter("q"); expect(w.box.text).toBe("q");
  w.filter.keep("two"); expect([w.filter.shown, w.filter.words]).toEqual([false, ""]);
});

test("files: git's list keeps odd names, drops nested repos and twins, and a name cut short", () => {
  expect(parseFiles("a b\n.md\0lib/x.rs\0lib/x.rs\0sub/\0half")).toEqual({ paths: ["a b\n.md", "lib/x.rs"], more: true });
  expect(parseFiles("a\0")).toEqual({ paths: ["a"], more: false });
  expect(parseFiles("")).toEqual({ paths: [], more: false });
});

test("files: a match in the name goes before one in a folder", async () => {
  const paths = ["retry/z.rs", "src/RETRY.rs", "docs/retries.md", "README.md", "a/retry/b/c.rs"], go = async () => true;
  expect(await search(paths, "retr", go)).toEqual({ paths: ["docs/retries.md", "src/RETRY.rs", "a/retry/b/c.rs", "retry/z.rs"], count: 4 });
  expect((await search(paths, "docs/ret", go)).paths).toEqual(["docs/retries.md"]);
  expect((await search(paths, "nope", go))).toEqual({ paths: [], count: 0 });
});

test("files: a big folder is looked through in turns, and stops when the words change", async () => {
  const paths = Array.from({ length: 12_000 }, (_, i) => `f${i}.rs`);
  let turns = 0;
  const all = await search(paths, "f", async () => { turns++; return true; });
  expect([turns, all.count, all.paths.length]).toEqual([2, 12_000, SHOWN]);
  expect(await search(paths, "f", async () => false)).toBe(null);
});
